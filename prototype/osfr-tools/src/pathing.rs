//! Answer to the client's path request (98/1): the objective breadcrumb and Take Me There.
//!
//! Evidence (FreeRealms.exe, `project/scripts/native_map/nmq.py`):
//! - Request: `RequestKynapsePath` `009cd010` builds `ClientPathRequestPacket` (ctor
//!   `008b7df0`, sub 1) and sends it with `BuildTunneledClientPacket` `0092a710`, whose
//!   writer `0091b8d0` fixes the layout: `u16 98`, `u8 1`, `u64` own actor handle
//!   (`0090b0f0`, `008fb810`), `u32 kind`, `u32 aux`, vec4 from, vec4 to (`0091a640`, four
//!   `f32` each), `u32` tail. 55 bytes. Kind 1 is the tracked objective's breadcrumb
//!   (`009cd010`). Kind 2 (aux 0) is Take Me There (`009ce560`), reached from
//!   `Ui.TakeMeToObjective` (`00c17c70` -> `008a8e50` -> `009cef10`) and
//!   `Ui.TakeMeToPointOfInterest` (`00c17c00` -> `008a8de0` -> `009ceee0`): from is the
//!   player, to is the objective (inside 50 m, or with no client route) or the first node of
//!   the client's own route to it. Its one shortcut is client-side: when a zone-hub POI (row
//!   notification type 7, row +0x28 per `00b98290`) shortens the route, the client sends the
//!   op-90 warpstone request (`00b991d0`) instead, which the warpstone code answers. Both
//!   kinds ask only when the squared 4D distance is at most `01810054` = 90000.0 (300 m),
//!   else kind 1 logs "too long. Not attempting"; neither sends anything then.
//! - Reply: dispatcher `009471a0` case 0x62 reads `i16 98`, `u8 sub` (`008f6a70`); sub 2 is
//!   the reply, read by `008faf30`: `u32 kind` (1 goes to `HandleKynapsePathReply`
//!   `009cd2f0`, 2 to `009cead0`), `u32 aux`, `i32 count`, `count` x vec4 (`008e7710`).
//!   `009cead0` reads only the count and nodes: it takes them, appends the rest of its own
//!   route, drops nodes behind the player (`010bba90`) and within 0.75 m of the next, and
//!   shows the trail; count 0 is its failure path too (state 3, one forced retry), and it
//!   asks again every 5 s while the route is open (`009ced20`).
//! - No reply: the request leaves state 1 (`+0xd0c`); after 10 s `UpdateBreadcrumbPathState`
//!   `009cd410` clears the breadcrumb target (kind 2: the same 10 s in `009ced20`). An
//!   empty (count 0) reply is the client's failure path: state 3, one immediate retry with
//!   the fallback flag, then it holds and asks again every 5 s once the player has moved
//!   10 m. A non-empty reply replaces the route with the nodes (start to goal) and the
//!   client re-requests as the player moves.
//!
//! Route (T554): the client ships its own road graph (`FabledRealms.map`), and kind 1 and
//! kind 2 follow it on its zone (`road_graph`). Each end snaps to the nearest road node
//! within the graph's `snap_radius_m`; A* over the roads gives the polyline, resampled
//! every [`STEP`] metres and ground-snapped. An end with no node in range, no path, a
//! route longer than `max_route_m`, another zone, or no loaded graph falls back to the
//! straight line. The stretches off the road go around the baked obstacles (`detour`).
//!
//! (R) Not recovered, chosen here: kind 2 gets the same path as kind 1; the reply echoes
//! the request's `kind` (the client routes the reply by it) and `aux`; the fallback is a
//! straight line sampled every [`STEP`] metres; road nodes in the
//! reply carry w = 1.0; the request handle and tail are ignored; the rate cap; "own zone"
//! means both points are covered by the zone's height grid and the start is within 300 m
//! of the server's position for the player.

//! (R) A refusal an honest client can meet is answered with the empty reply, not with silence:
//! a point off the height grid, a start far from the server's position (the request crossed a
//! teleport), more asks in a second than the cap, or an ask before the arrival is complete.
//! The client then retries at once and every 5 s; silence costs it 10 s and the walk.
//!
//! (R) Stall retry, reconstructed: no client message reports arrival, so the server can only
//! notice a stall on the next ask. After a kind-2 reply it remembers the target, the player's
//! position and the time; on the next kind-2 ask for the same target, a player still more than
//! 10 m from it who has moved less than 2 m is stalled and gets a different line — the straight
//! route, with its final anchor shifted 3 m to the side when that repeats the last reply.
use crate::{
    obstacles::Work,
    road_graph::RoadGraph,
    terrain::{HeightGrid, Terrain},
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

mod detour;

const FAMILY: u16 = 98;
const REQUEST: u8 = 1;
const REPLY: u8 = 2;
/// The objective breadcrumb (`009cd010` writes 1) and Take Me There (`009ce560` writes 2).
const KINDS: [u32; 2] = [1, 2];
/// Bytes of a reply before its points: header 3, kind 4, aux 4, count 4.
const REPLY_HEADER: usize = 15;
/// Bytes after the 3-byte header: handle 8, kind 4, aux 4, two vec4 32, tail 4.
const BODY: usize = 52;
/// The client's own limit: `01810054` = 90000.0 = 300 squared.
const MAX_RANGE_SQ: f32 = 90_000.0;
/// (R) Metres between samples. The client walks an effect along the polyline
/// (`009cbcf0`), so the shape matters more than the spacing.
pub const STEP: f32 = 5.0;
/// (R) The same on a route led around things, so no corner is cut.
const DETOUR_STEP: f32 = 2.0;
/// (R) What the ways around things may cost one answer, in obstacle triangles looked at (about
/// 10 ms on a 2024 laptop at worst); then the straight line stands. A session earns this much
/// again every `SEARCH_EVERY_MS` and saves up two of them: the client asks for both kinds every 5 s.
const ANSWER_WORK: usize = 1_500_000;
const SEARCH_EVERY_MS: u64 = 2_000;
/// (R) How long a stretch without a way is remembered, and how near its start counts as the same.
const NO_WAY_MS: u64 = 30_000;
const SAME_START_M: f32 = 5.0;
/// Hard cap on points per reply; 300 m / `STEP` + 1 = 61 never reaches it.
pub const MAX_POINTS: usize = 80;
/// (R) Answered requests per second per session. The client sends one every 5 s as the
/// player moves, plus one immediate retry after a failure.
pub const MAX_PER_SECOND: u32 = 4;
const WINDOW_MS: u64 = 1_000;

/// (R) Metres from the target that counts as arrived; a walker still beyond it has not
/// arrived. The tester asked the server to check the character really got there.
const ARRIVAL_M: f32 = 10.0;
/// (R) Metres of movement that counts as still moving. The client re-asks every 5 s while
/// the route is open, so a blocked walker moves less than this between asks.
const STALL_M: f32 = 2.0;
/// (R) Metres to shift the final anchor sideways when the straight line repeats the last
/// reply, so the stalled walker gets a different attempt.
const OFFSET_M: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Malformed,
    NotFinite,
    TooFar,
    OutOfZone,
    TooFast,
}

impl Refusal {
    /// Never sent by a real client: such a request gets no answer at all.
    fn is_forged(self) -> bool {
        matches!(self, Self::Malformed | Self::NotFinite | Self::TooFar)
    }
}

/// What became of one path request, for the diagnostic trace. No names, places or addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    /// 1 breadcrumb, 2 Take Me There; `None` when the request could not be read.
    pub kind: Option<u32>,
    /// The points sent, or why there were none.
    pub points: Result<usize, &'static str>,
    /// Obstacle triangles (and their like) looked at.
    pub work: usize,
}

/// Notes kept when nobody reads them.
const MAX_NOTES: usize = 64;

/// One session's path budget. Every staged copy of the gameplay holds the same one, so a
/// message that is refused as a whole still pays for the searches it asked for.
#[derive(Clone, Debug, Default)]
pub struct SessionPathing(Arc<Mutex<(Pathing, Vec<Note>)>>);

impl SessionPathing {
    fn lock(&self) -> MutexGuard<'_, (Pathing, Vec<Note>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `None`: not a path request, the caller carries on. Otherwise the reply, if there is one.
    pub fn answer(
        &self,
        inner: &[u8],
        zone: u32,
        player: [f32; 3],
        terrain: Option<&Terrain>,
        road: Option<&RoadGraph>,
        now_ms: u64,
    ) -> Option<Option<Vec<u8>>> {
        let mut session = self.lock();
        let spent = session.0.search.total;
        let answer = session.0.answer(inner, zone, player, terrain, road, now_ms)?;
        let work = session.0.search.total.wrapping_sub(spent);
        let points = match &answer {
            Ok(reply) => Ok((reply.len() - REPLY_HEADER) / 16),
            Err(why) => Err(match why {
                Refusal::Malformed => "malformed",
                Refusal::NotFinite => "not_finite",
                Refusal::TooFar => "too_far",
                Refusal::OutOfZone => "out_of_zone",
                Refusal::TooFast => "too_fast",
            }),
        };
        note(&mut session.1, inner, points, work);
        Some(match answer {
            Ok(reply) => Some(reply),
            Err(why) if why.is_forged() => None,
            Err(_) => failure(inner),
        })
    }

    /// The empty reply for a path request that came before the arrival was complete.
    pub fn not_arrived(&self, inner: &[u8]) -> Option<Vec<u8>> {
        let reply = failure(inner)?;
        note(&mut self.lock().1, inner, Err("not_arrived"), 0);
        Some(reply)
    }

    pub fn take_notes(&self) -> Vec<Note> {
        std::mem::take(&mut self.lock().1)
    }
}

fn note(notes: &mut Vec<Note>, inner: &[u8], points: Result<usize, &'static str>, work: usize) {
    if notes.len() < MAX_NOTES {
        notes.push(Note { kind: parse(inner).map(|request| request.kind), points, work });
    }
}

/// The client's own failure reply to a request that can be read: no points.
fn failure(inner: &[u8]) -> Option<Vec<u8>> {
    let request = parse(inner).filter(|request| KINDS.contains(&request.kind))?;
    Some(reply(request.kind, request.aux, &[]))
}

/// The budget itself. The gameplay holds it as `SessionPathing`.
#[derive(Clone, Debug, Default)]
pub struct Pathing {
    window_start_ms: u64,
    used: u32,
    last_walk: Option<Box<LastWalk>>,
    search: Search,
}

/// What this session's ways around things have cost lately, and where there was none.
#[derive(Clone, Debug, Default)]
struct Search {
    /// Work spent and not yet earned back, at `at_ms`.
    spent: usize,
    at_ms: u64,
    /// All work ever done, for the trace.
    total: usize,
    /// The last stretches without a way: zone, from, to and when that was found.
    no_way: Vec<(u32, [f32; 4], [f32; 4], u64)>,
}

impl Search {
    /// The work the next answer may use.
    fn allowance(&mut self, now_ms: u64) -> Work {
        let earned = now_ms.saturating_sub(self.at_ms).saturating_mul(ANSWER_WORK as u64) / SEARCH_EVERY_MS;
        self.spent = self.spent.saturating_sub(usize::try_from(earned).unwrap_or(usize::MAX));
        self.at_ms = now_ms;
        self.no_way.retain(|(.., at)| now_ms.saturating_sub(*at) < NO_WAY_MS);
        Work((2 * ANSWER_WORK).saturating_sub(self.spent).min(ANSWER_WORK))
    }

    /// Lead the first and the last stretch (the client's own points to and from the road, or the
    /// whole straight line) around what stands in the way. The roads between are free.
    fn around_things(&mut self, terrain: &Terrain, zone: u32, mut anchors: Vec<[f32; 4]>, now_ms: u64) -> Vec<[f32; 4]> {
        let mut work = self.allowance(now_ms);
        let given = work.0;
        // The first stretch has the first call on the work: the walker is there now.
        let stretches = BTreeSet::from([1, anchors.len() - 1]);
        let ways: Vec<_> = stretches.into_iter().map(|at| {
            let (from, to) = (anchors[at - 1], anchors[at]);
            let same = |a: [f32; 4], b: [f32; 4], within: f32| (a[0] - b[0]).hypot(a[2] - b[2]) <= within;
            if self.no_way.iter().any(|(z, a, b, _)| *z == zone && same(*a, from, SAME_START_M) && same(*b, to, 1.0)) {
                return (at, detour::Way::None);
            }
            let whole = work.0 == ANSWER_WORK;
            let way = detour::around(terrain, zone, from, to, &mut work);
            // Only a search that had the whole allowance says anything about the place.
            if matches!(way, detour::Way::None) && (whole || work.0 > 0) {
                self.no_way.truncate(3);
                self.no_way.insert(0, (zone, from, to, now_ms));
            }
            (at, way)
        }).collect();
        self.spent += given - work.0;
        self.total = self.total.wrapping_add(given - work.0);
        // The last stretch first: its corners do not move the first one's place.
        for (at, way) in ways.into_iter().rev() {
            if let detour::Way::Around(corners) = way {
                anchors.splice(at..at, corners);
            }
        }
        anchors
    }
}

/// (R) The last kind-2 reply, so the next ask for the same target can tell a stalled
/// walker from one still moving. Reconstructed: no client message reports arrival, so the
/// server can only notice a stall on the next ask. Boxed on `Pathing` (DONT-DO 6).
#[derive(Clone, Debug)]
struct LastWalk {
    target: [f32; 4],
    player: [f32; 3],
    at_ms: u64,
    /// Stalled asks in a row for this target; each gets a line unlike the one before.
    stalls: u32,
}

struct Request {
    kind: u32,
    aux: u32,
    from: [f32; 4],
    to: [f32; 4],
}

fn parse(inner: &[u8]) -> Option<Request> {
    let body = inner.strip_prefix(&[FAMILY as u8, 0, REQUEST])?;
    if body.len() != BODY {
        return None;
    }
    let word = |at: usize| crate::le::u32(body, at);
    let vec4 = |at: usize| {
        let [x, y, z, w] = [at, at + 4, at + 8, at + 12].map(|at| word(at).map(f32::from_bits));
        Some([x?, y?, z?, w?])
    };
    Some(Request {
        kind: word(8)?,
        aux: word(12)?,
        from: vec4(16)?,
        to: vec4(32)?,
    })
}

fn reply(kind: u32, aux: u32, points: &[[f32; 4]]) -> Vec<u8> {
    let mut out = vec![FAMILY as u8, 0, REPLY];
    out.extend(kind.to_le_bytes());
    out.extend(aux.to_le_bytes());
    out.extend((points.len() as i32).to_le_bytes());
    out.extend(points.iter().flatten().flat_map(|v| v.to_le_bytes()));
    out
}

impl Pathing {
    /// `None`: not a 98/1 kind 1 or 2 request, the caller carries on. `Some(Err)`: refused,
    /// see `Refusal::is_forged`. `Some(Ok)`: the 98/2 reply, a path or the client's empty failure reply.
    /// `road` is the content set's road graph (`None`: straight lines).
    pub fn answer(
        &mut self,
        inner: &[u8],
        zone: u32,
        player: [f32; 3],
        terrain: Option<&Terrain>,
        road: Option<&RoadGraph>,
        now_ms: u64,
    ) -> Option<Result<Vec<u8>, Refusal>> {
        if !inner.starts_with(&[FAMILY as u8, 0, REQUEST]) {
            return None;
        }
        let Some(request) = parse(inner) else {
            return Some(Err(Refusal::Malformed));
        };
        if !KINDS.contains(&request.kind) {
            return None;
        }
        Some(self.breadcrumb(&request, zone, player, terrain, road, now_ms))
    }

    fn breadcrumb(
        &mut self,
        request: &Request,
        zone: u32,
        player: [f32; 3],
        terrain: Option<&Terrain>,
        road: Option<&RoadGraph>,
        now_ms: u64,
    ) -> Result<Vec<u8>, Refusal> {
        let (from, to) = (request.from, request.to);
        if !from.iter().chain(&to).all(|v| v.is_finite()) {
            return Err(Refusal::NotFinite);
        }
        let sq = |a: f32, b: f32| (a - b) * (a - b);
        // Same test as the client (4D, inclusive); `!(<=)` also refuses overflow to infinity.
        let reach: f32 = (0..4).map(|i| sq(from[i], to[i])).sum();
        if !(reach <= MAX_RANGE_SQ) {
            return Err(Refusal::TooFar);
        }
        if !(sq(from[0], player[0]) + sq(from[2], player[2]) <= MAX_RANGE_SQ) {
            return Err(Refusal::OutOfZone);
        }
        // Only an answered request spends budget: a refusal costs next to nothing.
        if now_ms.saturating_sub(self.window_start_ms) >= WINDOW_MS {
            self.window_start_ms = now_ms;
            self.used = 0;
        }
        if self.used >= MAX_PER_SECOND {
            return Err(Refusal::TooFast);
        }
        let Some((terrain, grid)) = terrain.and_then(|t| Some((t, t.grid(zone)?))) else {
            self.used += 1;
            return Ok(reply(request.kind, request.aux, &[]));
        };
        if grid.height_at(from[0], from[2]).is_none() || grid.height_at(to[0], to[2]).is_none() {
            return Err(Refusal::OutOfZone);
        }
        self.used += 1;
        let road_anchors = route_anchors(road, zone, from, to);
        let stalled = request.kind == 2
            && self.last_walk.as_ref().is_some_and(|last| {
                let same_target = sq(to[0], last.target[0]) + sq(to[2], last.target[2]) <= 1.0;
                let not_arrived =
                    sq(player[0], to[0]) + sq(player[2], to[2]) > ARRIVAL_M * ARRIVAL_M;
                let barely_moved = sq(player[0], last.player[0])
                    + sq(player[2], last.player[2])
                    < STALL_M * STALL_M;
                // The request must not predate the remembered reply; a backwards clock makes
                // the remembered state unreliable.
                now_ms >= last.at_ms && same_target && not_arrived && barely_moved
            });
        let stalls = match self.last_walk.as_ref() {
            Some(last) if stalled => last.stalls.saturating_add(1),
            _ => 0,
        };
        let lines = if stalled {
            // Skip the road graph: the straight line between the client's own two points.
            let straight = route_anchors(None, zone, from, to);
            if stalls == 1 && road_anchors != straight {
                straight
            } else {
                // The straight line was the last reply (the road graph fell back to it, or the
                // walker stalled on it too): shift the end sideways, to the other side on each
                // further stall, so no two stalled replies in a row are the same line.
                offset_final(straight, grid, if stalls % 2 == 1 { 1.0 } else { -1.0 })
            }
        } else {
            road_anchors
        };
        // Also for a stalled walker: a player who only paused in front of a tent stalls too.
        let plain = lines.len();
        let anchors = self.search.around_things(terrain, zone, lines, now_ms);
        let step = if anchors.len() > plain { DETOUR_STEP } else { STEP };
        let points = sample(grid, &anchors, step);
        // Remember this kind-2 reply so the next ask can tell a stalled walker from one
        // still moving. Only a reply with nodes is worth remembering.
        if request.kind == 2 && !points.is_empty() {
            self.last_walk = Some(Box::new(LastWalk {
                target: to,
                player,
                at_ms: now_ms,
                stalls,
            }));
        }
        Ok(reply(request.kind, request.aux, &points))
    }
}

/// The polyline to sample: the road route for this zone when one applies, else the
/// straight line between the client's own two points.
fn route_anchors(
    road: Option<&RoadGraph>,
    zone: u32,
    from: [f32; 4],
    to: [f32; 4],
) -> Vec<[f32; 4]> {
    let nodes = road
        .filter(|graph| graph.zone() == zone)
        .and_then(|graph| graph.route([from[0], from[1], from[2]], [to[0], to[1], to[2]]));
    let Some(mut nodes) = nodes else {
        return vec![from, to];
    };
    // The nearest node can lie behind the walker, and every new ask then turned them round.
    // Join and leave the road beside the two ends instead; one node alone is no road.
    if let [first, second, ..] = nodes[..] {
        nodes[0] = beside(first, second, from);
        let end = nodes.len() - 1;
        nodes[end] = beside(nodes[end], if end == 1 { first } else { nodes[end - 1] }, to);
    } else {
        nodes.clear();
    }
    let mut anchors = Vec::with_capacity(nodes.len() + 2);
    anchors.push(from);
    anchors.extend(nodes.into_iter().map(|p| [p[0], p[1], p[2], 1.0]));
    anchors.push(to);
    anchors
}

/// The place on the road from node `a` to node `b` that is nearest to `point`.
fn beside(a: [f32; 3], b: [f32; 3], point: [f32; 4]) -> [f32; 3] {
    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
    let length = dx * dx + dz * dz;
    if length <= f32::EPSILON {
        return a;
    }
    let part = (((point[0] - a[0]) * dx + (point[2] - a[2]) * dz) / length).clamp(0.0, 1.0);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * part)
}

/// One point every `step` metres along the x/z polyline, with the ground height between
/// the client's own ends and the last height held across a hole in the grid.
fn sample(grid: &HeightGrid, anchors: &[[f32; 4]], step: f32) -> Vec<[f32; 4]> {
    let run: f32 = anchors
        .windows(2)
        .map(|pair| ((pair[1][0] - pair[0][0]).powi(2) + (pair[1][2] - pair[0][2]).powi(2)).sqrt())
        .sum();
    let segments = ((run / step).ceil() as usize).clamp(1, MAX_POINTS - 1);
    let first = anchors.first().copied().unwrap_or([0.0; 4]);
    let last = anchors.last().copied().unwrap_or(first);
    let mut y = first[1];
    (0..=segments)
        .map(|i| {
            // The ends are the client's own points; between them follow the ground,
            // holding the last height across a hole in the grid.
            let mut point = match i {
                0 => first,
                _ if i == segments => last,
                _ => along(anchors, run * i as f32 / segments as f32),
            };
            if i != 0 && i != segments {
                y = grid.height_at(point[0], point[2]).unwrap_or(y);
                point[1] = y;
            }
            point
        })
        .collect()
}

/// The point `distance` metres along the polyline, clamped to its ends; zero-length
/// segments (a road node equal to a client point) are skipped.
fn along(anchors: &[[f32; 4]], distance: f32) -> [f32; 4] {
    let mut left = distance.max(0.0);
    for pair in anchors.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        if length > 0.0 && left <= length {
            let t = left / length;
            return std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
        }
        left -= length;
    }
    anchors.last().copied().unwrap_or([0.0; 4])
}

/// Shift the final anchor [`OFFSET_M`] metres to one side (`side` 1.0 or -1.0, perpendicular
/// to the last segment), on the ground [`sample`] snaps to, so a straight line that repeats
/// the last reply becomes a different attempt for a stalled walker.
fn offset_final(anchors: Vec<[f32; 4]>, grid: &HeightGrid, side: f32) -> Vec<[f32; 4]> {
    let mut anchors = anchors;
    if anchors.is_empty() {
        return anchors;
    }
    // Direction of the last segment; a single point has no direction, so shift along x.
    let (dx, dz) = if anchors.len() >= 2 {
        let prev = anchors[anchors.len() - 2];
        let last = anchors[anchors.len() - 1];
        (last[0] - prev[0], last[2] - prev[2])
    } else {
        (1.0, 0.0)
    };
    let length = (dx * dx + dz * dz).sqrt();
    // Perpendicular to the segment: (-dz, dx), normalised.
    let (px, pz) = if length > 0.0 {
        (-dz / length, dx / length)
    } else {
        (0.0, 1.0)
    };
    let last_idx = anchors.len() - 1;
    anchors[last_idx][0] += px * OFFSET_M * side;
    anchors[last_idx][2] += pz * OFFSET_M * side;
    // Put the shifted anchor on the ground the sample snaps to.
    if let Some(height) = grid.height_at(anchors[last_idx][0], anchors[last_idx][2]) {
        anchors[last_idx][1] = height;
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{obstacles::{CELL_M, ZoneObstacles}, terrain::HeightGrid};

    /// A goal behind walls on all sides, and much low clutter round the start: every search looks
    /// until its work is used up. One answer, and one session, still cost no more than allowed.
    #[test]
    fn a_goal_without_a_way_costs_a_bounded_search() {
        let mut ground = HeightGrid::new([-100.0, -100.0], [100.0, 100.0], 2.0).unwrap();
        let p = |x: f32, z: f32| [x, 0.0, z];
        ground.add_triangle([p(-100.0, -100.0), p(100.0, -100.0), p(100.0, 100.0)]);
        ground.add_triangle([p(-100.0, -100.0), p(100.0, 100.0), p(-100.0, 100.0)]);
        let mut faces = Vec::new();
        for ([x0, z0], [x1, z1]) in [([40., -9.], [58., -9.]), ([58., -9.], [58., 9.]), ([58., 9.], [40., 9.]), ([40., 9.], [40., -9.])] {
            faces.push([[x0, 0.0, z0], [x1, 0.0, z1], [x1, 5.0, z1]]);
            faces.push([[x0, 0.0, z0], [x1, 5.0, z1], [x0, 5.0, z0]]);
        }
        for i in 0..12_000 {
            let (x, z) = ((i % 110) as f32 * 0.14 - 7.7, (i / 110) as f32 * 0.14 - 7.7);
            faces.push([[x, 0.1, z], [x + 0.1, 0.1, z], [x, 0.1, z + 0.1]]);
        }
        let dir = std::env::temp_dir().join(format!("osfr-path-budget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("zone_7.hgt"), ground.to_bytes()).unwrap();
        let mesh = ZoneObstacles::from_world_triangles(faces, CELL_M).unwrap();
        std::fs::write(dir.join("zone_7.obs"), mesh.to_bytes()).unwrap();
        for terrain in [Terrain::load(&dir).unwrap(), Terrain::load_paged(&dir).unwrap()] {
            let mut search = Search::default();
            let mut ask = |x: f32, now_ms: u64| {
                let line = vec![[0.0, 0.0, 0.0, 1.0], [x, 0.0, 0.0, 1.0]];
                assert_eq!(search.around_things(&terrain, 7, line.clone(), now_ms), line, "the straight line stands");
                search.spent
            };
            assert_eq!(ask(49.0, 10_000), ANSWER_WORK);
            assert_eq!(ask(49.0, 10_000), ANSWER_WORK, "the same goal is not searched again");
            assert_eq!(ask(47.0, 10_000), 2 * ANSWER_WORK);
            assert_eq!(ask(51.0, 10_000), 2 * ANSWER_WORK, "nothing left");
            assert_eq!(ask(53.0, 10_000 + SEARCH_EVERY_MS), 2 * ANSWER_WORK, "one more after a while");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
