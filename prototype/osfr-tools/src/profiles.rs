//! Native class selection backed by verified private profile payloads.
//! Unlock timing and the small opening XP curve are reconstructed local rules.
use crate::inventory::Inventory;
use crate::startup_selfdata::{JobProfile, ProfileAbility};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    sync::{Arc, LazyLock},
};

/// L052: the staff jobs, Referee (58) and Enforcer (20), with provenance per row in
/// `data/content/staff_jobs.json`. A file that does not load leaves no staff jobs (fails
/// closed, never panics); `bundled_staff_jobs_load` keeps the shipped file usable.
static STAFF_JOBS: LazyLock<Vec<StaffJob>> = LazyLock::new(|| {
    serde_json::from_str::<StaffJobFile>(include_str!("../data/content/staff_jobs.json"))
        .ok()
        .filter(StaffJobFile::is_valid)
        .map(|file| file.jobs)
        .unwrap_or_default()
});

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StaffJobFile {
    schema_version: u32,
    jobs: Vec<StaffJob>,
}

impl StaffJobFile {
    fn is_valid(&self) -> bool {
        let ids: BTreeSet<_> = self.jobs.iter().map(|job| job.id).collect();
        self.schema_version == 1
            && ids.len() == self.jobs.len()
            && self.jobs.len() <= 4
            && self.jobs.iter().all(|job| {
                job.id > 0
                    && job.item_classes.len() <= 64
                    && (1..=16).contains(&job.default_items.len())
                    && job.default_items.iter().all(|item| *item > 0)
                    && !job.source.trim().is_empty()
            })
    }
}

/// One staff job's fields of the client's `ClientPcProfile` record (reader `0x00911d60`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StaffJob {
    id: i32,
    name_id: i32,
    description_id: i32,
    #[serde(rename = "type")]
    kind: i32,
    icon: i32,
    ability_bg_image_set: i32,
    badge_image_set: i32,
    button_image_set: i32,
    members_only: bool,
    /// Item class -> its unknown value, written in key order like every captured record.
    item_classes: BTreeMap<i32, i32>,
    /// The outfit the job is worn in, as attachments only: never granted as owned items.
    default_items: Vec<i32>,
    /// Evidence for the row; only checked to be present.
    source: String,
}

fn dwords(values: &[i32]) -> impl Iterator<Item = u8> + '_ {
    values.iter().flat_map(|value| value.to_le_bytes())
}

/// L926: a job's cumulative XP to reach each level 1..=20. The server owns the curve: the client
/// only draws the rank and the percent toward the next one (38/14, the self-data job record).
/// `job_xp_curve.json` gives a job its own curve (level n -> n+1 weighted n^exponent); a job without
/// one, and content without the file, keeps the local (R) 100-XP-per-level curve.
#[derive(Clone, Debug, PartialEq)]
pub struct RankCurve {
    levels: [u32; 20],
    /// L927: what one unit of the job's repeatable activity pays and what that unit is.
    rate: Option<(u32, String)>,
}

impl RankCurve {
    fn of(levels: [u32; 20]) -> Self {
        Self { levels, rate: None }
    }

    pub fn flat() -> Self {
        Self::of(std::array::from_fn(|level| level as u32 * 100))
    }

    fn shaped(total: u32, exponent: f64) -> io::Result<Self> {
        if !(19..=10_000_000).contains(&total) || !(0.0..=4.0).contains(&exponent) {
            return Err(invalid("job xp curve out of bounds"));
        }
        let weights: Vec<f64> = (1..20).map(|n| f64::from(n).powf(exponent)).collect();
        let sum: f64 = weights.iter().sum();
        let (mut levels, mut done) = ([0u32; 20], 0.0);
        for (step, weight) in weights.iter().enumerate() {
            done += weight;
            let at = (f64::from(total) * done / sum).round() as u32;
            levels[step + 1] = at.max(levels[step] + 1);
        }
        Ok(Self::of(levels))
    }

    /// The level `xp` reaches, 1 to 20.
    pub fn level(&self, xp: u32) -> u32 {
        1 + self.levels[1..]
            .iter()
            .take_while(|&&needed| xp >= needed)
            .count() as u32
    }

    /// Percent of the way from this level to the next (0 at 20).
    pub fn percent(&self, xp: u32) -> u32 {
        let level = self.level(xp) as usize;
        if level >= 20 {
            return 0;
        }
        let (low, high) = (self.levels[level - 1], self.levels[level]);
        ((u64::from(xp - low) * 100) / u64::from(high - low)) as u32
    }

    /// The XP a job holds at the start of `level` (clamped to 1..=20).
    pub fn xp_for(&self, level: u32) -> u32 {
        self.levels[(level.clamp(1, 20) - 1) as usize]
    }

    /// L927: what one unit of the job's repeatable activity pays (`activity_xp` in
    /// `job_xp_curve.json`); `None` leaves the activity's own constant in force.
    pub fn activity_xp(&self) -> Option<u32> {
        self.rate.as_ref().map(|(xp, _)| *xp)
    }

    /// The same rate, only when one unit is a kill (the combat jobs'; the Adventurer's unit is a
    /// coin, so its rate never prices a kill).
    pub fn kill_xp(&self) -> Option<u32> {
        let (xp, unit) = self.rate.as_ref()?;
        (unit == "kill").then_some(*xp)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurveFile {
    schema_version: u32,
    exponent: f64,
    #[serde(default)]
    source: serde_json::Value,
    jobs: Vec<CurveRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurveRow {
    profile_id: i32,
    #[serde(default)]
    job: String,
    total_to_20: u32,
    /// L927: XP for one unit of the job's repeatable activity, and what that unit is.
    #[serde(default)]
    activity_xp: Option<u32>,
    #[serde(default)]
    activity: String,
    #[serde(default)]
    source: String,
}

/// The per-job curves of `directory/job_xp_curve.json`; none when the file is absent.
pub fn load_curves(directory: &Path) -> io::Result<BTreeMap<i32, RankCurve>> {
    let path = directory.join("job_xp_curve.json");
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let bytes = fs::read(path)?;
    if bytes.len() > 65_536 {
        return Err(invalid("job xp curve file exceeds bounds"));
    }
    let file: CurveFile = serde_json::from_slice(&bytes).map_err(invalid)?;
    if file.schema_version != 1 {
        return Err(invalid("unsupported job xp curve file"));
    }
    let mut curves = BTreeMap::new();
    for row in file.jobs {
        let mut curve = RankCurve::shaped(row.total_to_20, file.exponent)?;
        if let Some(xp) = row.activity_xp {
            if !(1..=100_000).contains(&xp) || row.activity.trim().is_empty() {
                return Err(invalid("job xp curve activity rate out of bounds"));
            }
            curve.rate = Some((xp, row.activity));
        }
        if curves.insert(row.profile_id, curve).is_some() {
            return Err(invalid("job xp curve names a profile twice"));
        }
    }
    Ok(curves)
}

/// A job record's rank, XP percent and stars for `xp` experience on `curve`: the rank, the
/// percent toward the next rank (0 at 20), no stars. L107: the startup self data uses it too.
pub(crate) fn progression_bytes(xp: u32, curve: &RankCurve) -> [u8; 12] {
    let rank = curve.level(xp) as i32;
    let mut bytes = [0; 12];
    bytes[..4].copy_from_slice(&rank.to_le_bytes());
    bytes[4..8].copy_from_slice(&(curve.percent(xp) as i32).to_le_bytes());
    // The third native field is StarsAvailable, not total experience.
    // Ability-star spending is not implemented in this opening slice.
    bytes[8..].copy_from_slice(&0i32.to_le_bytes());
    bytes
}

impl StaffJob {
    /// The record up to its equipment list, in the layout of the 16 captured records: eight
    /// header dwords, the members-only byte, (R) a zero tenth dword (a per-job index in the
    /// captures; OSFR sends 0), the class map (key, class, unknown), (R) the five unnamed
    /// fields (byte, two dwords, byte, dword) as zero like OSFR, then rank 20 (OSFR grants staff
    /// jobs at level 20), percent, stars available, stars earned and an unknown dword, all 0.
    fn prefix(&self) -> Vec<u8> {
        let mut bytes: Vec<u8> = dwords(&[
            self.id,
            self.name_id,
            self.description_id,
            self.kind,
            self.icon,
            self.ability_bg_image_set,
            self.badge_image_set,
            self.button_image_set,
        ])
        .collect();
        bytes.push(u8::from(self.members_only));
        bytes.extend(dwords(&[0, self.item_classes.len() as i32]));
        for (class, unknown) in &self.item_classes {
            bytes.extend(dwords(&[*class, *class, *unknown]));
        }
        bytes.extend([0; 1 + 4 + 4 + 1 + 4]);
        bytes.extend(dwords(&[20, 0, 0, 0, 0]));
        bytes
    }

    /// The whole record: no equipment rows, then the tail every captured non-combat record
    /// carries (a zero dword, eight empty ability rows, the zero sentinel).
    fn record(&self) -> Vec<u8> {
        let mut bytes = self.prefix();
        bytes.extend(dwords(&[0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        bytes
    }

    /// The same record as a typed self-data row (opcode 12), with no equipment rows.
    fn row(&self) -> JobProfile {
        let empty = ProfileAbility {
            kind: 0,
            kind_fields: Vec::new(),
            common_fields: None,
            common_flag: None,
        };
        JobProfile {
            map_key: self.id as u32,
            opaque_before_equipment_without_key: self.prefix()[4..].to_vec(),
            after_equipment_value: 0,
            abilities: vec![empty; 8],
            trailing_records: Vec::new(),
        }
    }
}

/// L052: this session's staff jobs. None of it is in `ProfileState`, so no save holds it.
#[derive(Clone, Copy, Debug, Default)]
struct StaffSession {
    /// Fixed at login from the account role (`Gateway::bind_account_role`).
    granted: bool,
    /// A staff job worn over the active job: what the client shows, nothing else.
    worn: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileState {
    pub version: u32,
    pub active: i32,
    pub unlocked: BTreeSet<i32>,
    pub experience: BTreeMap<i32, u32>,
}

#[derive(Deserialize)]
struct Profile {
    id: i32,
    offset: usize,
    length: usize,
    sha256: String,
    serialized_hex: String,
    rank_offset: usize,
    equipment_offset: usize,
    equipment_length: usize,
}

#[derive(Deserialize)]
struct Content {
    schema_version: u32,
    active_offset: usize,
    active_sha256: String,
    profiles: Vec<Profile>,
    default_state: ProfileState,
    starter_items: BTreeMap<i32, Vec<i32>>,
}

#[derive(Clone)]
pub struct Profiles {
    content: Arc<Content>,
    state: ProfileState,
    waiting: Waiting,
    staff: StaffSession,
    curves: Arc<BTreeMap<i32, RankCurve>>,
}

/// The learned jobs that are unknown here: those of a newer release that another device of the player
/// has. Nothing here reads them; `Profiles::saved` puts them back into the save.
#[derive(Clone, Debug, Default)]
struct Waiting {
    /// Job -> its experience, if it has any.
    jobs: BTreeMap<i32, Option<u32>>,
    /// The active job, if it is one of them, and the known one that is active instead.
    active: Option<(i32, i32)>,
}

impl Waiting {
    /// Takes the unknown jobs out of `state`. A known job is active then, the default one if it can be.
    fn take(state: &mut ProfileState, known: &BTreeSet<i32>, default: i32) -> Self {
        let unknown: Vec<i32> = state.unlocked.iter().copied().filter(|id| *id > 0 && !known.contains(id)).collect();
        let mut waiting = Self::default();
        for id in unknown {
            state.unlocked.remove(&id);
            waiting.jobs.insert(id, state.experience.remove(&id));
        }
        if waiting.jobs.contains_key(&state.active)
            && let Some(id) = state.unlocked.get(&default).or(state.unlocked.first()).copied()
        {
            waiting.active = Some((state.active, id));
            state.active = id;
        }
        waiting
    }
}

/// W176: one job a trainer NPC teaches (`job_trainers.json`). The job, trainer pointer and
/// "Become a <job>" locale label are documented per row. That a menu choice immediately grants
/// the job, without the original quest, is reconstructed policy (R).
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trainer {
    pub npc: u64,
    pub profile: i32,
    /// Human name, used in chat lines only.
    pub job: String,
    /// Client locale id of the menu label ("Become a Miner").
    pub label_string_id: u32,
    /// A prerequisite: another job at this rank first. The recovered client text names level 20
    /// (e.g. the Ninja board wants a level 20 Archer); the shipped row is the (R) rank-5
    /// playtest reduction on the local rank curve.
    #[serde(default)]
    pub requires: Option<Requirement>,
    /// Evidence for the row; not read by the server.
    pub source: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub profile: i32,
    pub job: String,
    pub rank: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrainerFile {
    schema_version: u32,
    trainers: Vec<Trainer>,
}

/// Why a trainer would not teach a job. Nothing changes on any of these.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LearnDenied {
    Busy,
    Unavailable,
    AlreadyKnown,
    NeedsRank { job: String, rank: u32 },
}

impl LearnDenied {
    pub fn message(&self) -> String {
        match self {
            Self::Busy => "Finish what you are doing first.".into(),
            Self::Unavailable => "Job training is not available here.".into(),
            Self::AlreadyKnown => "You already know that job.".into(),
            Self::NeedsRank { job, rank } => {
                format!("Come back when you are a level {rank} {job}.")
            }
        }
    }
}

fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn decode(text: &str) -> io::Result<Vec<u8>> {
    if text.len() % 2 != 0 || text.len() > 131072 {
        return Err(invalid("invalid profile bytes"));
    }
    text.as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(invalid)?;
            u8::from_str_radix(text, 16).map_err(invalid)
        })
        .collect()
}

/// English names in the recovered profile catalogue (piece 031).
pub(crate) fn job_name(profile: i32) -> Option<&'static str> {
    Some(match profile {
        1 => "Adventurer",
        2 => "Ninja",
        4 => "Postman",
        11 => "Medic",
        12 => "Wizard",
        14 => "Miner",
        16 => "Blacksmith",
        20 => "Enforcer",
        32 => "Warrior",
        35 => "Archer",
        43 => "Brawler",
        45 => "Chef",
        48 => "Kart Driver",
        49 => "Demo Derby Driver",
        52 => "Soccer Star",
        58 => "Referee",
        120 => "Card Duelist",
        137 => "Fisherman",
        _ => return None,
    })
}

/// The chat line for an item that another job wears: up to three jobs by name.
pub(crate) fn wrong_job(slot: i32, jobs: &[i32]) -> String {
    let verb = if slot == 7 { "use" } else { "wear" };
    let plural = |&job: &i32| {
        let name = job_name(job)?;
        Some(name.strip_suffix("man").map_or_else(|| format!("{name}s"), |stem| format!("{stem}men")))
    };
    let names: Option<Vec<String>> = jobs.iter().map(plural).collect();
    match names.as_deref() {
        Some([one]) => format!("Only {one} can {verb} this."),
        Some([one, two]) => format!("Only {one} and {two} can {verb} this."),
        Some([one, two, three]) => format!("Only {one}, {two} and {three} can {verb} this."),
        _ => format!("Your job cannot {verb} this."),
    }
}

impl Profiles {
    pub fn load(directory: &Path, state: Option<ProfileState>) -> io::Result<Self> {
        Self::load_with_retired_job(directory, state, None)
    }

    /// Load a saved snapshot that may still carry a predecessor derby marker naming
    /// `retired_job`. T023 unlocked the pre-derby job, so content that no longer ships it would
    /// otherwise fail the subset check below before `Gameplay::load` can skip the marker (F206
    /// review). Only that one unknown id and its experience are dropped, and only when it was
    /// actually unlocked; every other unknown job waits (`Waiting`).
    pub(crate) fn load_with_retired_job(
        directory: &Path,
        state: Option<ProfileState>,
        retired_job: Option<i32>,
    ) -> io::Result<Self> {
        let bytes = fs::read(directory.join("profiles.json"))?;
        if bytes.len() > 1_048_576 {
            return Err(invalid("profile content exceeds bounds"));
        }
        let content: Content = serde_json::from_slice(&bytes).map_err(invalid)?;
        if content.schema_version != 1 || content.profiles.len() > 32 {
            return Err(invalid("unsupported profile content"));
        }
        let mut ids = BTreeSet::new();
        for profile in &content.profiles {
            let bytes = decode(&profile.serialized_hex)?;
            if profile.length != bytes.len()
                || digest(&bytes) != profile.sha256
                || profile
                    .rank_offset
                    .checked_add(12)
                    .is_none_or(|end| end > bytes.len())
                || profile
                    .equipment_offset
                    .checked_add(profile.equipment_length)
                    .is_none_or(|end| end > bytes.len())
                || !ids.insert(profile.id)
            {
                return Err(invalid("profile proof or bounds differ"));
            }
        }
        if STAFF_JOBS.iter().any(|job| ids.contains(&job.id)) {
            return Err(invalid("a staff job id is also a player job"));
        }
        let mut state = state.unwrap_or_else(|| content.default_state.clone());
        if let Some(job) = retired_job.filter(|job| *job > 0 && !ids.contains(job))
            && state.unlocked.remove(&job)
        {
            state.experience.remove(&job);
            eprintln!("profiles: dropped retired job {job} from the saved progression");
        }
        let waiting = Waiting::take(&mut state, &ids, content.default_state.active);
        if state.version != 1
            || !state.unlocked.contains(&state.active)
            || !state.unlocked.is_subset(&ids)
            || state
                .experience
                .keys()
                .any(|id| !state.unlocked.contains(id))
        {
            return Err(invalid("invalid class progression snapshot"));
        }
        Ok(Self {
            content: Arc::new(content),
            state,
            waiting,
            staff: StaffSession::default(),
            curves: Arc::new(load_curves(directory)?),
        })
    }

    /// The job's XP curve: its own from `job_xp_curve.json`, else the local 100-XP curve.
    /// Every job's own curve, shared (reward payouts carry it to rank their packets).
    pub fn curves(&self) -> Arc<BTreeMap<i32, RankCurve>> {
        Arc::clone(&self.curves)
    }

    pub fn curve(&self, profile: i32) -> RankCurve {
        self.curves
            .get(&profile)
            .cloned()
            .unwrap_or_else(RankCurve::flat)
    }

    /// L927: what one unit of the job's repeatable activity pays (`job_xp_curve.json`); `None`
    /// when the job has no rate, and the caller's own constant applies.
    pub fn activity_xp(&self, profile: i32) -> Option<u32> {
        self.curves.get(&profile).and_then(RankCurve::activity_xp)
    }

    /// The job's rate per kill, for the combat jobs.
    pub fn kill_xp(&self, profile: i32) -> Option<u32> {
        self.curves.get(&profile).and_then(RankCurve::kill_xp)
    }

    /// Load a reward's progression snapshot, keeping `current`'s staff jobs (granted and
    /// worn): they belong to the session, and no snapshot carries them (L052).
    pub fn adopt(
        current: &Option<Self>,
        directory: &Path,
        state: ProfileState,
    ) -> io::Result<Self> {
        let mut next = Self::load(directory, Some(state))?;
        if let Some(current) = current {
            next.staff = current.staff;
            // `state` comes from this session, which knows nothing of the jobs that wait.
            if next.waiting.jobs.is_empty() {
                next.waiting = current.waiting.clone();
            }
        }
        Ok(next)
    }

    pub fn state(&self) -> &ProfileState {
        &self.state
    }

    /// `state` as the save has it, with the jobs that wait. The one that was active is active again
    /// where it is known, unless the player has switched since.
    pub fn saved(&self) -> ProfileState {
        let mut state = self.state.clone();
        for (&id, &experience) in &self.waiting.jobs {
            state.unlocked.insert(id);
            state.experience.extend(experience.map(|xp| (id, xp)));
        }
        if let Some((active, _)) = self.waiting.active.filter(|(_, instead)| *instead == state.active) {
            state.active = active;
        }
        state
    }
    pub fn active(&self) -> i32 {
        self.state.active
    }

    /// L052: grant this session the staff jobs (moderators and admins, decided at login).
    pub fn set_staff_jobs(&mut self, granted: bool) {
        self.staff = StaffSession {
            granted,
            worn: None,
        };
    }

    fn staff_job(&self, id: i32) -> Option<&'static StaffJob> {
        let job = STAFF_JOBS.iter().find(|job| job.id == id);
        job.filter(|_| self.staff.granted)
    }

    /// Whether `id` is a staff job this session was granted.
    pub fn is_staff_job(&self, id: i32) -> bool {
        self.staff_job(id).is_some()
    }

    /// The staff jobs' self-data rows (none unless granted). Their rank stays 20.
    pub fn staff_rows(&self) -> Vec<JobProfile> {
        if !self.staff.granted {
            return Vec::new();
        }
        STAFF_JOBS.iter().map(StaffJob::row).collect()
    }

    /// The job the client shows: a worn staff job, else the active job. Everything else (XP,
    /// quests, trainers, abilities, saves) reads `active`, so a staff job never reaches it.
    pub fn shown(&self) -> i32 {
        self.staff.worn.unwrap_or(self.state.active)
    }

    /// L052: wear granted staff job `id` over the active job and return its 38/21. An error
    /// (not granted, or an outfit the catalogue cannot dress) changes nothing.
    pub fn wear_staff_job(&mut self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        if !self.is_staff_job(id) {
            return Err(invalid("not a staff job of this session"));
        }
        let activation = self.activation(id, inventory)?;
        self.staff.worn = Some(id);
        Ok(activation)
    }

    /// The attachment list `id` is shown in: a staff job's outfit, else the job's worn items.
    pub fn attachments(&self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        match self.staff_job(id) {
            Some(job) => inventory
                .outfit_attachments(&job.default_items)
                .ok_or_else(|| invalid("staff job outfit is unavailable")),
            None => inventory.profile_attachments(id),
        }
    }

    pub fn starter_items(&self, profile: i32) -> &[i32] {
        self.content
            .starter_items
            .get(&profile)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    /// F228: every starter item id across every job profile. A starter outfit piece is granted
    /// free when its job is learned or reselected, so the store resells it for 0 wherever the
    /// player got that copy.
    pub fn all_starter_items(&self) -> BTreeSet<i32> {
        self.content
            .starter_items
            .values()
            .flatten()
            .copied()
            .collect()
    }
    pub fn unlock(&mut self, profile: i32) -> io::Result<bool> {
        if !self.has_profile(profile) {
            return Err(invalid("unknown class unlock"));
        }
        Ok(self.state.unlocked.insert(profile))
    }
    fn has_profile(&self, profile: i32) -> bool {
        self.content.profiles.iter().any(|p| p.id == profile)
    }

    /// The job's level on its curve, 1 to 20.
    pub fn rank(&self, profile: i32) -> u32 {
        self.curve(profile)
            .level(self.state.experience.get(&profile).copied().unwrap_or(0))
    }

    /// (R) Any unlocked job at `rank` or higher; the client locale's guild-creation rule.
    pub fn has_job_rank(&self, rank: u32) -> bool {
        self.state
            .unlocked
            .iter()
            .any(|&profile| self.rank(profile) >= rank)
    }

    /// W176: read the optional `job_trainers.json`. Absent means no trainers. A row naming a job
    /// the profile content lacks is a content error, so a typo cannot silently offer nothing.
    pub fn load_trainers(&self, directory: &Path) -> io::Result<Vec<Trainer>> {
        let path = directory.join("job_trainers.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if bytes.len() > 65_536 {
            return Err(invalid("job trainer content exceeds bounds"));
        }
        let file: TrainerFile = serde_json::from_slice(&bytes).map_err(invalid)?;
        if file.schema_version != 1 || file.trainers.len() > 128 {
            return Err(invalid("unsupported job trainer content"));
        }
        let mut seen = BTreeSet::new();
        for trainer in &file.trainers {
            let required = trainer.requires.as_ref();
            if trainer.npc == 0
                || trainer.label_string_id == 0
                || trainer.job.trim().is_empty()
                || trainer.job.len() > 40
                || !self.has_profile(trainer.profile)
                || trainer.source.trim().is_empty()
                || trainer.source.len() > 1024
                || required.is_some_and(|r| {
                    r.job.trim().is_empty()
                        || r.job.len() > 40
                        || !(1..=20).contains(&r.rank)
                        || r.profile == trainer.profile
                        || !self.has_profile(r.profile)
                })
                || !seen.insert((trainer.npc, trainer.profile))
            {
                return Err(invalid("invalid job trainer row"));
            }
        }
        Ok(file.trainers)
    }

    /// W176 (R): a trainer teaches a job the player lacks, once. The caller has already proved
    /// the menu choice was offered, the range, and that the player is not busy.
    pub fn learn(&mut self, trainer: &Trainer) -> Result<(), LearnDenied> {
        if !self.has_profile(trainer.profile) {
            return Err(LearnDenied::Unavailable);
        }
        if self.state.unlocked.contains(&trainer.profile) {
            return Err(LearnDenied::AlreadyKnown);
        }
        if let Some(need) = &trainer.requires
            && (!self.state.unlocked.contains(&need.profile) || self.rank(need.profile) < need.rank)
        {
            return Err(LearnDenied::NeedsRank {
                job: need.job.clone(),
                rank: need.rank,
            });
        }
        self.state.unlocked.insert(trainer.profile);
        Ok(())
    }

    /// Developer: set the active job's experience outright.
    pub fn set_experience(&mut self, xp: u32) -> bool {
        let previous = self.state.experience.insert(self.state.active, xp);
        previous != Some(xp)
    }

    /// Whether `add_experience(amount)` would succeed for the active job.
    pub fn can_add_experience(&self, amount: u32) -> bool {
        self.state
            .experience
            .get(&self.state.active)
            .copied()
            .unwrap_or(0)
            .checked_add(amount)
            .is_some()
    }

    pub fn add_experience(&mut self, amount: u32) -> io::Result<bool> {
        if amount == 0 {
            return Ok(false);
        }
        if !self.can_add_experience(amount) {
            return Err(invalid("class experience overflow"));
        }
        let xp = self.state.experience.entry(self.state.active).or_default();
        *xp += amount;
        Ok(true)
    }

    /// Native readers FUN_008d86e0 (38/14) and FUN_008d8910 (38/18).
    /// Ranks come from the job's curve (L926); native star balances stay 0.
    pub fn experience_packets(&self, previous_xp: u32) -> Vec<Vec<u8>> {
        let xp = self
            .state
            .experience
            .get(&self.state.active)
            .copied()
            .unwrap_or(0);
        let curve = self.curve(self.state.active);
        let rank = curve.level(xp) as i32;
        let old_rank = curve.level(previous_xp) as i32;
        let mut packets = Vec::new();
        // Rank notification must precede the full update, which installs rank.
        if rank > old_rank {
            let mut packet = vec![38, 0, 18, 0];
            packet.extend(self.state.active.to_le_bytes());
            packet.extend(rank.to_le_bytes());
            packets.push(packet);
        }
        let mut packet = vec![38, 0, 14, 0];
        for value in [self.state.active, rank, curve.percent(xp) as i32, 0, 0, 0] {
            packet.extend(value.to_le_bytes());
        }
        packets.push(packet);
        packets
    }

    fn progression_bytes(&self, id: i32) -> [u8; 12] {
        progression_bytes(
            self.state.experience.get(&id).copied().unwrap_or(0),
            &self.curve(id),
        )
    }

    /// Apply before inventory splices, while original profile offsets are valid.
    pub fn patch_self(&self, template: &[u8]) -> io::Result<Vec<u8>> {
        let mut bytes = template.to_vec();
        for profile in &self.content.profiles {
            let end = profile
                .offset
                .checked_add(profile.length)
                .ok_or_else(|| invalid("profile offset overflow"))?;
            let original = bytes
                .get(profile.offset..end)
                .ok_or_else(|| invalid("truncated self profile"))?;
            if digest(original) != profile.sha256 {
                return Err(invalid("self profile differs from proof"));
            }
            let offset = profile.offset + profile.rank_offset;
            bytes[offset..offset + 12].copy_from_slice(&self.progression_bytes(profile.id));
        }
        let offset = self.content.active_offset;
        let end = offset
            .checked_add(4)
            .ok_or_else(|| invalid("active class offset overflow"))?;
        let original = bytes
            .get(offset..end)
            .ok_or_else(|| invalid("missing active class"))?;
        if digest(original) != self.content.active_sha256 {
            return Err(invalid("self active class differs from proof"));
        }
        bytes[offset..end].copy_from_slice(&self.state.active.to_le_bytes());
        Ok(bytes)
    }

    /// Change the active job after validating it is unlocked. The 38/21 activation is a
    /// separate [`Self::activation`] call so a caller can repair the outfit first.
    /// Every real job change also takes a worn staff job off (L052).
    pub fn activate(&mut self, id: i32) -> io::Result<()> {
        if !self.state.unlocked.contains(&id) {
            return Err(invalid("that class has not been unlocked"));
        }
        self.state.active = id;
        self.staff.worn = None;
        Ok(())
    }

    /// Activate `id` and return the 38/21 activation for the current inventory.
    /// Callers that repair the outfit first call [`Self::activate`], repair, then
    /// [`Self::activation`], because the attachment list must match what is worn.
    pub fn select(&mut self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        self.activate(id)?;
        self.activation(id, inventory)
    }

    pub fn activation(&self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        let payload = self.record(id, inventory)?;
        let mut packet = vec![38, 0, 21, 0];
        packet.extend((payload.len() as u32).to_le_bytes());
        packet.extend(payload);
        packet.extend(self.attachments(id, inventory)?);
        packet.extend(3001i32.to_le_bytes());
        packet.extend(4005i32.to_le_bytes());
        packet.extend(0i32.to_le_bytes());
        Ok(packet)
    }

    /// 38/15 adds a job to the client's list without switching to it and plays the new-job notice
    /// (`ClientUpdatePacketAddProfileAbilitySetApl`, `009392c0` case 0xf: the 38/21 record alone).
    pub fn add_packet(&self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        let payload = self.record(id, inventory)?;
        let mut packet = vec![38, 0, 15, 0];
        packet.extend((payload.len() as u32).to_le_bytes());
        packet.extend(payload);
        Ok(packet)
    }

    fn record(&self, id: i32, inventory: &Inventory) -> io::Result<Vec<u8>> {
        Ok(match self.staff_job(id) {
            Some(job) => job.record(),
            None => {
                let profile = self
                    .content
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| invalid("unknown active class"))?;
                let mut payload = decode(&profile.serialized_hex)?;
                payload[profile.rank_offset..profile.rank_offset + 12]
                    .copy_from_slice(&self.progression_bytes(id));
                payload.splice(
                    profile.equipment_offset..profile.equipment_offset + profile.equipment_length,
                    inventory.profile_equipment(id),
                );
                payload
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::RankCurve;

    #[test]
    fn the_flat_curve_keeps_one_level_per_hundred_xp() {
        let flat = RankCurve::flat();
        for (xp, level, percent) in [
            (0, 1, 0),
            (99, 1, 99),
            (100, 2, 0),
            (1_850, 19, 50),
            (1_900, 20, 0),
            (9_999, 20, 0),
        ] {
            assert_eq!(
                (flat.level(xp), flat.percent(xp)),
                (level, percent),
                "xp {xp}"
            );
        }
        assert_eq!(flat.xp_for(5), 400);
    }

    #[test]
    fn a_shaped_curve_rises_and_ends_at_its_total() {
        let curve = RankCurve::shaped(22_600, 1.5).unwrap();
        assert_eq!(curve.level(0), 1);
        assert_eq!(curve.xp_for(20), 22_600);
        assert_eq!(curve.level(22_600), 20);
        assert_eq!(curve.level(22_599), 19);
        let steps: Vec<u32> = (2..=20)
            .map(|l| curve.xp_for(l) - curve.xp_for(l - 1))
            .collect();
        assert!(
            steps.windows(2).all(|w| w[0] <= w[1]),
            "each level costs at least the last"
        );
        for xp in [0, 500, 7_777, 22_000] {
            let level = curve.level(xp);
            assert!(curve.xp_for(level) <= xp && curve.percent(xp) < 100);
        }
        assert!(RankCurve::shaped(10, 1.5).is_err() && RankCurve::shaped(9_000, 9.0).is_err());
    }

    #[test]
    fn the_release_curves_cover_every_job_once() {
        let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release");
        let curves = super::load_curves(&release).unwrap();
        assert_eq!(curves.len(), 17);
        assert_eq!(curves[&137].xp_for(20), 7_500, "Fisherman");
        assert_eq!(curves[&120].xp_for(20), 81_300, "Card Duelist");
        assert!(
            super::load_curves(&release.join("no-such-dir"))
                .unwrap()
                .is_empty()
        );
    }

    /// L927: the file's `activity_xp` and `activity` parse, reach `Profiles`, and a job without one
    /// (or content without the file) leaves `None`, so each site keeps its own constant.
    #[test]
    fn the_activity_rates_parse_reach_profiles_and_fall_back_to_none() {
        let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release");
        let curves = super::load_curves(&release).unwrap();
        let rates: Vec<(i32, u32)> = curves
            .iter()
            .filter_map(|(id, curve)| Some((*id, curve.activity_xp()?)))
            .collect();
        assert_eq!(
            rates,
            [
                (1, 14),
                (2, 4),
                (4, 93),
                (11, 3),
                (12, 6),
                (14, 63),
                (16, 77),
                (32, 2),
                (35, 4),
                (43, 4),
                (45, 86),
                (48, 97),
                (49, 78),
                (52, 99),
                (120, 466),
                (137, 8)
            ],
            "Pet Trainer (121) has none"
        );
        let profiles = super::Profiles::load(&release, None).unwrap();
        assert_eq!(profiles.activity_xp(137), Some(8));
        assert_eq!(profiles.activity_xp(121), None);
        assert_eq!(profiles.activity_xp(9_999), None, "an unknown job");
        assert_eq!(
            profiles.kill_xp(32),
            Some(2),
            "the Warrior's unit is a kill"
        );
        assert_eq!(profiles.kill_xp(1), None, "the Adventurer's unit is a coin");
        assert_eq!(profiles.kill_xp(137), None, "a catch is not a kill");
        let flat = RankCurve::flat();
        assert_eq!((flat.activity_xp(), flat.kill_xp()), (None, None));
    }

    #[test]
    fn a_rate_needs_its_unit_and_a_sane_amount() {
        let directory = std::env::temp_dir().join(format!("osfr-curve-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let load = |row: &str| {
            let file = format!(
                r#"{{"schema_version": 1, "exponent": 1.5, "jobs": [{{"profile_id": 1, "total_to_20": 9000{row}}}]}}"#
            );
            std::fs::write(directory.join("job_xp_curve.json"), file).unwrap();
            super::load_curves(&directory)
        };
        let rate = load(r#", "activity_xp": 5, "activity": "kill""#).unwrap();
        assert_eq!(rate[&1].kill_xp(), Some(5));
        assert_eq!(load("").unwrap()[&1].activity_xp(), None);
        assert!(load(r#", "activity_xp": 5"#).is_err(), "no unit");
        assert!(load(r#", "activity_xp": 0, "activity": "kill""#).is_err());
        assert!(load(r#", "activity_xp": 100001, "activity": "kill""#).is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn bundled_staff_jobs_load() {
        let ids: Vec<i32> = super::STAFF_JOBS.iter().map(|job| job.id).collect();
        assert_eq!(
            ids,
            [58, 20],
            "data/content/staff_jobs.json must stay valid"
        );
    }
}
