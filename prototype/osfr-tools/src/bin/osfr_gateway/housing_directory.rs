//! Shared housing directory. Only this gateway event loop writes the sidecar. Each operation
//! reads a fresh, bounded ledger and publishes a single atomic replacement before replying.
//! Entries are not grants: check the current owner account, lot, lock and ignores on every use.
use super::*;
use osfr_tools::housing::LotSnapshot;
use osfr_tools::housing_rating::{
    Browse, CandidateInfoReply, CandidateRatingInfo, DirectoryEntry, DirectoryRequest as Request,
    MAX_STRING, Page, encode_page, vote_reply,
};
use serde::{Deserialize, Serialize};
use std::{cell::LazyCell, io::Read};

const DIRECTORY_BYTES: u64 = 8 * 1024 * 1024; // Local JSON ceiling, not a client limit.
const PAGE_SIZE: usize = 50;
const SEARCH_MS: u64 = 2_500; // 00ac7260: 2500.0 default; milliseconds reconstructed.

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
    owner: u64,
    account: u64,
    property: i32,
    published: u64,
    name: String,
    description: String,
    keywords: String,
    // Build Guides/Gameplay/Housing: one vote per account per house. Don't cache a separate
    // aggregate that can get out of step on a failed write or unpublish.
    votes: BTreeMap<u64, u8>,
}

type Directory = BTreeMap<u64, Listing>;

fn valid_text(value: &str) -> bool {
    value.len() <= MAX_STRING && !value.contains(['<', '>']) && !value.chars().any(char::is_control)
}

fn valid_name(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 64 && valid_text(value)
}

impl Listing {
    fn valid(&self) -> bool {
        self.owner != 0 && self.account != 0 && self.property > 0 && self.published != 0
            && valid_name(&self.name) && valid_text(&self.description) && valid_text(&self.keywords)
            && self.votes.iter().all(|(&account, stars)| {
                account != 0 && account != self.account && (1..=5).contains(stars)
            })
    }

    fn rating(&self) -> f32 {
        let count = self.votes.len();
        if count == 0 {
            return 0.0;
        }
        let sum: u64 = self.votes.values().copied().map(u64::from).sum();
        (sum as f64 / count as f64) as f32
    }

    fn eligible(&self, viewer: Viewer) -> bool {
        viewer.account != self.account && viewer.character != self.owner
            && !self.votes.contains_key(&viewer.account)
    }

    fn candidate(&self, house: u64, name: &str, viewer: Viewer) -> CandidateRatingInfo {
        CandidateRatingInfo {
            candidate_id: house.to_string(),
            owner_name: name.to_owned(),
            house_name: self.name.clone(),
            rating: self.rating(),
            votes: self.votes.len() as i32,
            has_rating: true,
            can_vote: self.eligible(viewer),
        }
    }
}

fn path(state: &Path) -> PathBuf {
    state.with_extension("housing-directory.json")
}

fn load(state: &Path) -> io::Result<Directory> {
    let file = match fs::File::open(path(state)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Directory::new()),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(DIRECTORY_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > DIRECTORY_BYTES {
        return Err(invalid_io("housing directory exceeds local storage limit"));
    }
    let listings: Directory = serde_json::from_slice(&bytes).map_err(invalid_io)?;
    if listings.iter().any(|(&id, row)| id == 0 || !row.valid()) {
        return Err(invalid_io("invalid housing directory"));
    }
    Ok(listings)
}

fn persist(state: &Path, listings: &Directory) -> io::Result<()> {
    let bytes = serde_json::to_vec(listings).map_err(invalid_io)?;
    if bytes.len() as u64 > DIRECTORY_BYTES {
        return Err(invalid_io("housing directory exceeds local storage limit"));
    }
    osfr_tools::character_store::replace_bytes(&path(state), &bytes)
}

/// Only an owner lookup hint for a legacy lot id. Admission rechecks the actual lot below.
pub(super) fn owner(state: &Path, house: u64) -> Option<u64> {
    Some(load(state).ok()?.get(&house)?.owner)
}

/// A 127/14 can describe many lots; consult the ledger at most once per admission.
pub(super) fn publications(state: &Path) -> impl Fn(&LotSnapshot, u64) -> bool + '_ {
    let directory = LazyCell::new(move || load(state).ok());
    move |lot: &LotSnapshot, account| {
        !lot.locked && directory.as_ref()
            .and_then(|rows| rows.get(&lot.lot_guid))
            .is_some_and(|row| {
                row.owner == lot.owner_guid && row.account == account && row.property == lot.property_id
            })
    }
}

#[derive(Clone, Copy)]
struct Viewer {
    character: u64,
    account: u64,
    visiting: Option<u64>,
}

impl Viewer {
    fn from_session(me: &Session) -> Self {
        Self {
            character: me.character_guid,
            account: me.account_guid,
            visiting: me.gateway.visiting_house(),
        }
    }
}

struct Owner {
    account: u64,
    name: String,
    friend: bool,
    open: BTreeMap<u64, i32>,
}

// One account read per request at most, and one strict save read per relevant offline owner.
// Never serve a disk copy while the owner has a selected session (including while zoning).
fn resolve<'a>(
    me: &'a Session,
    options: &'a Options,
    world: &'a SharedWorld,
    sessions: &'a SessionMap,
) -> impl Fn(u64) -> Option<Owner> + 'a {
    let accounts = LazyCell::new(move || AccountStore::load(options.account_store.as_ref()?).ok());
    move |guid| {
        if world.trade_recovery.contains_key(&guid) {
            return None;
        }
        let live = std::iter::once(me).chain(sessions.values())
            .find(|s| s.selected_character && s.character_guid == guid);
        let (account, name) = if let Some(session) = live {
            let id = world.identities.get(&guid).or(session.social_identity.as_ref())?;
            if id.account_id != session.account_guid || id.character_guid != guid {
                return None;
            }
            (session.account_guid, id.name.display())
        } else {
            if world.active_sessions.contains_key(&guid) {
                return None;
            }
            let record = accounts.as_ref()?.character(guid)?;
            (record.owner_account_id, record.identity.display_name())
        };
        if account == 0 || name.is_empty() || !valid_text(&name) {
            return None;
        }
        let friend = guid != me.character_guid && house_visits::relationship(
            world, &options.state, guid, account, me.character_guid,
        )?;
        let lots = match live {
            Some(session) => session.gateway.gameplay()?.own_house_lots(),
            None => house_visits::offline_lots(me.gateway.gameplay()?, &options.state, guid, None)?,
        };
        let open = lots.into_iter().filter(|lot| lot.owner_guid == guid && !lot.locked)
            .map(|lot| (lot.lot_guid, lot.property_id)).collect();
        Some(Owner { account, name, friend, open })
    }
}

impl Owner {
    fn shows(&self, house: u64, row: &Listing) -> bool {
        self.account == row.account && self.open.get(&house) == Some(&row.property)
    }
}

fn visible<'a>(
    owners: &'a BTreeMap<u64, Option<Owner>>,
    house: u64,
    row: &Listing,
) -> Option<&'a Owner> {
    owners.get(&row.owner)?.as_ref().filter(|owner| owner.shows(house, row))
}

fn info(correlation: u64, candidates: Vec<CandidateRatingInfo>) -> io::Result<Vec<u8>> {
    CandidateInfoReply { correlation, candidates }.encode_inner()
}

/// A missing, stale or denied publication has the same wire result as an unknown id. A
/// successful removal drops the votes in the same replacement as the listing itself.
fn handle(
    directory: &mut Directory,
    viewer: Viewer,
    request: Request<'_>,
    resolve: impl Fn(u64) -> Option<Owner>,
) -> io::Result<(Vec<Vec<u8>>, bool)> {
    let who = viewer.character;
    let mut replies = Vec::new();
    let mut changed = false;
    match request {
        Request::Publish { house, owner, name, description, keywords } => {
            if viewer.visiting == Some(house) && owner == who && valid_name(name)
                && valid_text(description) && valid_text(keywords)
                && let Some(source) = resolve(who)
                && source.account == viewer.account
                && let Some(&property) = source.open.get(&house)
            {
                // Retrying Publish must not erase votes, rename an active entry or bump New.
                if !directory.contains_key(&house) {
                    let latest = directory.values().map(|l| l.published).max().unwrap_or(0);
                    let published = latest.checked_add(1).ok_or_else(|| invalid_io("publication order"))?;
                    directory.insert(house, Listing {
                        owner: who, account: viewer.account, property, published,
                        name: name.to_owned(), description: description.to_owned(),
                        keywords: keywords.to_owned(), votes: BTreeMap::new(),
                    });
                    changed = true;
                }
                let listing = &directory[&house];
                if listing.owner == who && source.shows(house, listing) {
                    replies.push(info(who, vec![listing.candidate(house, &source.name, viewer)])?);
                }
            }
        }
        Request::Remove { house } => {
            // A locked home may still be taken down. Only the original publisher can do it.
            if directory.get(&house).is_some_and(|row| row.owner == who && row.account == viewer.account) {
                let row = directory.remove(&house).expect("publisher matched");
                let publisher = resolve(who);
                let name = publisher.as_ref().map_or("", |source| source.name.as_str());
                let mut candidate = row.candidate(house, name, viewer);
                candidate.has_rating = false;
                candidate.rating = 0.0;
                candidate.votes = 0;
                replies.push(info(who, vec![candidate])?);
                changed = true;
            }
        }
        Request::Vote { house, voter, stars } => {
            replies.push(vote_reply().to_vec());
            if voter == who && viewer.visiting == Some(house)
                && let Some(row) = directory.get_mut(&house)
                && row.eligible(viewer)
                && let Some(owner) = resolve(row.owner)
                && owner.shows(house, row)
            {
                row.votes.insert(viewer.account, stars);
                replies.push(info(who, vec![row.candidate(house, &owner.name, viewer)])?);
                changed = true;
            }
        }
        Request::Info { correlation, owner, house } => {
            // A blank id is sent for the owner's list. On entry the caller may instead be
            // looking at the currently visited house, not their own set of properties.
            let target = house.or_else(|| viewer.visiting.filter(|_| owner == who || owner == 0));
            let mut candidates = Vec::new();
            let mut owners = BTreeMap::new();
            for (&id, row) in directory.iter() {
                if target.map_or(owner != row.owner, |target| target != id) {
                    continue;
                }
                owners.entry(row.owner).or_insert_with(|| resolve(row.owner));
                if let Some(source) = visible(&owners, id, row) {
                    candidates.push(row.candidate(id, &source.name, viewer));
                }
            }
            replies.push(info(correlation, candidates)?);
        }
        request => {
            let (page, correlation, mode, search) = match request {
                Request::Browse(mode) => (Page::Browse, who, mode, None),
                Request::Search { correlation, query } => (Page::Search, correlation, Browse::Popular, Some(query.to_lowercase())),
                Request::Featured { correlation } => (Page::Featured, correlation, Browse::Popular, None),
                _ => unreachable!(),
            };
            let mut owners = BTreeMap::new();
            for row in directory.values() {
                owners.entry(row.owner).or_insert_with(|| resolve(row.owner));
            }
            let mut rows = Vec::new();
            for (&house, row) in directory.iter() {
                let Some(owner) = visible(&owners, house, row) else { continue };
                if mode == Browse::Friends && !owner.friend {
                    continue;
                }
                if let Some(query) = &search && !query.is_empty()
                    && ![&owner.name, &row.name, &row.keywords, &row.description]
                        .iter().any(|text| text.to_lowercase().contains(query))
                {
                    continue;
                }
                rows.push(DirectoryEntry {
                    house, owner: row.owner, owner_name: &owner.name, name: &row.name,
                    keywords: &row.keywords, description: &row.description,
                    rating: row.rating(), votes: row.votes.len() as i32,
                });
            }
            // New is publication order (R). No reliable last-visit timestamps exist; equal
            // ratings and vote counts use a deterministic house id tie-breaker instead.
            rows.sort_unstable_by(|a, b| {
                if mode == Browse::New {
                    directory[&b.house].published.cmp(&directory[&a.house].published)
                } else {
                    b.rating.total_cmp(&a.rating).then(b.votes.cmp(&a.votes))
                }.then(a.house.cmp(&b.house))
            });
            let total = rows.len();
            rows.truncate(PAGE_SIZE);
            replies.push(encode_page(page, correlation, &rows, total)?);
        }
    }
    Ok((replies, changed))
}

/// Called for each gateway-validated tunnel after the account action budget, before the rest of its
/// bundle. The directory has its own file and checks the saved lot on every use, so it needs nothing
/// from its neighbours.
pub(super) fn route(
    me: &mut Session,
    child: &[u8],
    options: &Options,
    world: &SharedWorld,
    sessions: &SessionMap,
    now_ms: u64,
) -> Result<bool, Box<dyn std::error::Error>> {
    if !matches!(child.get(..2), Some([5 | 6, 0])) || child.get(7..9) != Some(&[174, 0])
        || !me.selected_character || !me.gateway.is_world_loaded()
        || me.gateway.gameplay().and_then(Gameplay::visit_catalog).is_none()
    {
        return Ok(false);
    }
    let Some(mut request) = Request::decode(&child[7..]) else { return Ok(false) };
    if matches!(request, Request::Search { .. }) {
        if me.last_housing_search_ms.is_some_and(|previous| now_ms.saturating_sub(previous) < SEARCH_MS) {
            return Ok(true);
        }
        me.last_housing_search_ms = Some(now_ms);
    }
    if let Request::Publish { name, description, keywords, .. } = &request
        && [*name, *description, *keywords].iter().any(|text| {
            !text.is_empty() && me.chat_permissions.authorize_free_text(text).is_err()
        })
    {
        return Ok(true);
    }
    let starred;
    if let Request::Publish { name, description, keywords, .. } = &mut request {
        starred = [*name, *description, *keywords].map(osfr_tools::name_filter::star);
        [*name, *description, *keywords] = starred.each_ref().map(String::as_str);
    }
    let mut directory = match load(&options.state) {
        Ok(directory) => directory,
        Err(error) => {
            event(json!({"event": "housing_directory_unavailable", "reason": error.to_string()}));
            // Don't disconnect a player entering a house or overwrite an unreadable ledger.
            // The ordinary 174/16 handler can still answer with an empty list.
            return Ok(false);
        }
    };
    // The client says "published" by itself, whatever the server answers.
    let locked = matches!(&request, Request::Publish { house, .. } if me.gateway.gameplay()
        .and_then(|game| game.own_house_lot(*house)).is_some_and(|lot| lot.locked));
    let (mut replies, changed) = handle(&mut directory, Viewer::from_session(me), request,
        resolve(me, options, world, sessions))?;
    if locked {
        replies.push(osfr_tools::chat::system(
            "Your house is locked, so it was not published. Unlock it in the house options, then publish it again.",
        ));
    }
    let replies: Vec<_> = replies.iter().map(|packet| wrap_application(packet)).collect();
    me.bundle_budget.stage(&replies)?;
    if changed && let Err(error) = persist(&options.state, &directory) {
        event(json!({"event": "housing_directory_write_failed", "reason": error.to_string()}));
        return Ok(true);
    }
    for reply in replies {
        me.queue_shared_message(&reply)?;
    }
    Ok(true)
}

/// The same rating and eligibility are needed before a visitor's first 174/16, in the
/// 127/45 zone record and the owner's 127/39 list. Don't expose an unlocked visitor copy.
pub(super) fn project(
    me: &Session,
    options: &Options,
    world: &SharedWorld,
    sessions: &SessionMap,
    replies: &mut [Vec<u8>],
) -> io::Result<()> {
    let mut packets = replies.iter_mut().filter(|p| {
        p.starts_with(&[5, 0, 1]) && matches!(p.get(7..11), Some([127, 0, 39 | 45, 0]))
    }).peekable();
    if packets.peek().is_none() {
        return Ok(());
    }
    let Ok(directory) = load(&options.state) else { return Ok(()) };
    if directory.is_empty() {
        return Ok(());
    }
    let resolve = resolve(me, options, world, sessions);
    let viewer = Viewer::from_session(me);
    let mut owners = BTreeMap::new();
    for packet in packets {
        if let Some(updated) = osfr_tools::housing_native::project_directory(&packet[7..], |record| {
            let Some(listing) = directory.get(&record.instance_guid) else { return false };
            if record.owner_guid != listing.owner || record.is_locked {
                return false;
            }
            owners.entry(listing.owner).or_insert_with(|| resolve(listing.owner));
            let Some(owner) = visible(&owners, record.instance_guid, listing) else { return false };
            record.owner_name.clone_from(&owner.name);
            record.house_name.clone_from(&listing.name);
            record.description.clone_from(&listing.description);
            record.keyword_list.clone_from(&listing.keywords);
            record.rating = listing.rating();
            record.votes = listing.votes.len() as i32;
            record.has_rating = true;
            record.can_vote = listing.eligible(viewer);
            true
        })? {
            *packet = wrap_application(&updated);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "housing_directory_tests.rs"]
mod tests;
