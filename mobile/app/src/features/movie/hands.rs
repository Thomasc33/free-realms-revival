//! A test's hands: how a script plays a whole game with a finger of its own (`open movie.auto`). They
//! look at the movie as a player does, and never talk to the server.
use super::{
    arcade,
    host::number,
    three::{Cell, FALLS, KINDS, POWERS, Tiles, WILD, corner, middle, tiles},
};
use crate::{
    flash::{Film, REACH, Value, Ways},
    taps,
};
use glam::Vec2;

/// What the finger does next, in points of the screen.
pub enum Do {
    /// Down at the first point, along the others, and up at the last.
    Way(Vec<Vec2>),
    /// Stay down, here.
    Hold(Vec2),
}

/// The match-three movies.
const THREE: [&str; 5] = ["mining", "farming", "forging", "artifact", "mailsorting"];

pub fn next(movie: &str, film: &mut Film) -> Option<Do> {
    if !film.caught_up() {
        return None;
    }
    let movie = movie.to_lowercase();
    if movie.contains("smelting") {
        return smelting(film);
    }
    if movie.contains("cooking") {
        return cooking(film);
    }
    if movie.contains("treasurewar") {
        return treasure(film);
    }
    let ways = match movie.as_str() {
        game if game.contains("chess") => chess(film),
        game if game.contains("checkers") => checkers(film),
        game if THREE.iter().any(|three| game.contains(three)) => return three(film).map(Do::Way),
        game if arcade::is(game, arcade::SPOT) => return spot(film).map(Do::Way),
        game if arcade::is(game, arcade::TOWERS) => return towers(film).map(Do::Way),
        game if game.contains("sword") => return sword(film),
        game if game.contains("music") => return music(film),
        _ => return None,
    };
    // Take what can be taken, else any move, but not the same each time.
    let takes = ways.iter().any(|way| way.takes);
    let ways: Vec<_> = ways.into_iter().filter(|way| way.takes == takes).collect();
    let way = any(&ways)?;
    Some(Do::Way([way.from, way.to].map(|at| film.point(at)).to_vec()))
}

/// For the movies whose pieces are carried: from where to where they may go now.
pub fn carries(movie: &str) -> Option<Ways> {
    fn ends(ways: Vec<Way>) -> Vec<taps::Way> {
        ways.into_iter().map(|Way { from, to, held, .. }| taps::Way { from, to, held }).collect()
    }
    match movie {
        "game_chess.gfx" => {
            // A tap on the head of a piece is far from where it stands, but this movie names only the right one.
            Some((|film| ends(chess(film)), Vec2::INFINITY, chess_pieces))
        }
        "game_checkers.gfx" => Some((|film| ends(checkers(film)), REACH, |_| Vec::new())),
        _ => None,
    }
}

/// One of them, not the same each time.
fn any<T>(all: &[T]) -> Option<&T> {
    all.get(chance(all.len()))
}

/// Play a card, or turn one of the other side's.
fn treasure(film: &mut Film) -> Option<Do> {
    let Value::String(phase) = film.look_up("_root.phase") else { return None };
    let (clips, half) = match phase.as_str() {
        "choose" => (["hand.card1", "hand.card2", "hand.card3", "hand.card4", "hand.card5"], Vec2::new(54.0, 73.0)),
        "attack" => (["board.theirs0", "board.theirs1", "board.theirs2", "board.theirs3", "board.theirs4"], Vec2::new(39.0, 40.0)),
        _ => return None,
    };
    // Only what can be pressed has a slot.
    let clip = clips.into_iter().find(|clip| there(film, &format!("_root.{clip}.slot")))?;
    let place = Vec2::new(at(film, &format!("_root.{clip}._x")), at(film, &format!("_root.{clip}._y")));
    Some(Do::Way(vec![film.point(place + half); 2]))
}

/// The part of a cooking or smelting that is being played.
const ROUND: &str = "GameClient.oRef.oCurrentRound";

fn round(film: &mut Film, name: &str) -> f32 {
    at(film, &format!("{ROUND}.{name}"))
}

fn is(film: &mut Film, name: &str) -> bool {
    film.look_up(&format!("{ROUND}.{name}")) == Value::Bool(true)
}

fn tap(film: &mut Film, clip: &str) -> Do {
    let place = root(film, &format!("{ROUND}.{clip}"));
    Do::Way(vec![film.point(place); 2])
}

/// Smash the ore, measure the powder, blow the fire, pour the metal.
fn smelting(film: &mut Film) -> Option<Do> {
    if is(film, "bEndRound") {
        return None;
    }
    if there(film, &format!("{ROUND}.oHammer.nCount")) {
        let points = round(film, "aPts.length").clamp(0.0, 256.0) as i32;
        // They lie at random, so one may lie under another.
        let whole: Vec<_> = (0..points).filter(|i| round(film, &format!("aPts.{i}.nbClicks")) > 0.0).collect();
        let point = any(&whole)?;
        return Some(tap(film, &format!("aPts.{point}.mcRef")));
    }
    if there(film, &format!("{ROUND}.oBucket.nTotalMix")) {
        let measure = round(film, "oBucket.nMeasure") / 100.0;
        return pour(film, (measure > 0.0).then_some(measure));
    }
    // The bellows: from one end of their arm to the other.
    there(film, &format!("{ROUND}.mcFollow._x")).then(|| {
        // The game measures around this point of the whole movie, where its arrows are, not around the bellows.
        let arm = ["_x", "_y"].map(|side| at(film, &format!("{ROUND}.mcFollow.{side}")));
        let arm = Vec2::from_array(arm);
        let long = film.size().y * 0.25;
        let turn = |degrees: f32| film.point(arm + Vec2::from_angle(degrees.to_radians()) * long);
        // It rests at each end, so that the movie sees both; the oven cools whenever nobody pumps.
        Do::Way((0..96).map(|step| turn(if step / 4 % 2 == 0 { 118.0 } else { 62.0 })).collect())
    })
}

/// Chop, smash, measure, add and stir. Other steps are left to a person.
fn cooking(film: &mut Film) -> Option<Do> {
    if is(film, "bEndRound") {
        return None;
    }
    if there(film, &format!("{ROUND}.oChopKnife.nChopCt")) {
        let knife = center(film, &format!("{ROUND}.mcRef.mcKnife"));
        return Some(Do::Way(vec![film.point(knife); 2]));
    }
    if there(film, &format!("{ROUND}.oHammer.nCount")) {
        let all = round(film, "aFruit.length").clamp(0.0, 16.0) as i32;
        let fruit = (0..all).find(|i| {
            let mut count = |name| round(film, &format!("aFruit.{i}.{name}"));
            count("nSmashes") < count("nTotalSmashes")
        })?;
        let fruit = center(film, &format!("{ROUND}.aFruit.{fruit}.mcRef"));
        return Some(Do::Way(vec![film.point(fruit); 2]));
    }
    if there(film, &format!("{ROUND}.oBucket.nTotalMix")) {
        let need = round(film, "oBucket.nRequiredMix") / round(film, "oBucket.nTotalMix");
        return pour(film, Some(need));
    }
    if there(film, &format!("{ROUND}.oStirBowl.nStirCounter")) {
        let zone = format!("{ROUND}.mcRef.mcHitZone");
        let middle = root(film, &zone);
        let wide = Vec2::new(at(film, &format!("{zone}._width")), at(film, &format!("{zone}._height"))) * 0.3;
        // Clockwise on the screen is with the growing angle.
        let way = if round(film, "oStirBowl.nRequiredStirDirection") == 0.0 { -1.0 } else { 1.0 };
        let place = |step: i32| middle + wide * Vec2::from_angle(way * step as f32 * 0.5);
        return Some(Do::Way((0..100).map(|step| film.point(place(step))).collect()));
    }
    let next = format!("{ROUND}.aListIngredients.{}", round(film, "nPartsRemoved"));
    let Value::String(next) = film.look_up(&next) else { return None };
    let all = round(film, "aParts.length").clamp(0.0, 16.0) as i32;
    let part = (0..all).find(|i| film.look_up(&format!("{ROUND}.aParts.{i}.sIngredient")) == Value::String(next.clone()))?;
    let way = [format!("{ROUND}.aParts.{part}.mcRef"), format!("{ROUND}.mcRef.mcBottom")].map(|clip| root(film, &clip));
    Some(Do::Way([way[0], way[0], way[1], way[1], way[1]].map(|at| film.point(at)).to_vec()))
}

/// Tilt the bucket as far as it pours without spilling, until this part of it is out, or all.
fn pour(film: &mut Film, part: Option<f32>) -> Option<Do> {
    let total = round(film, "oBucket.nTotalMix").max(1.0);
    let (left, good) = (round(film, "oBucket.nMix") / total, round(film, "oBucket.nGoodMix") / total);
    let falling = round(film, "oBucket.aParticles.length") > 0.0;
    if left <= 0.0 || part.is_some_and(|part| good >= part - 0.02 || (falling && 1.0 - left >= part)) {
        return None;
    }
    // It pours once it is tilted further than what is left in it needs, to the last drop too.
    let (first, last) = (round(film, "nFirstAngle"), round(film, "nLastAngle"));
    let tilt = first + (last - first) * (1.0 - left + 0.1);
    let up = if is(film, "bIsPouring") { (tilt + 90.0) * round(film, "nMouseSensitivity") } else { 0.0 };
    let size = film.size();
    Some(Do::Hold(film.point(Vec2::new(size.x * 0.5, size.y * 0.75 - up))))
}

/// Where a clip lies in the whole movie.
fn root(film: &mut Film, clip: &str) -> Vec2 {
    on_stage(film, clip, Vec2::ZERO)
}

/// The middle of what a clip shows, for one that is drawn beside its own place.
fn center(film: &mut Film, clip: &str) -> Vec2 {
    let bounds = film.ask(&format!("{clip}.getBounds"), &[]);
    let edge = |name: &str| match &bounds {
        Value::Object(edges) => edges.get(name).and_then(number).unwrap_or(0.0) as f32,
        _ => 0.0,
    };
    let center = Vec2::new(edge("xMin") + edge("xMax"), edge("yMin") + edge("yMax")) / 2.0;
    on_stage(film, clip, center)
}

fn on_stage(film: &mut Film, clip: &str, mut place: Vec2) -> Vec2 {
    let mut clip = clip.to_owned();
    for _ in 0..8 {
        // The root itself is moved by what part of the movie is shown.
        if !there(film, &format!("{clip}._parent._x")) {
            break;
        }
        let mut of = |name: &str| at(film, &format!("{clip}.{name}"));
        let scale = Vec2::new(of("_xscale"), of("_yscale")) / 100.0;
        let turn = Vec2::from_angle(of("_rotation").to_radians());
        place = Vec2::new(of("_x"), of("_y")) + turn.rotate(place * scale);
        clip.push_str("._parent");
    }
    place
}

/// A piece of a board game carried to a square.
struct Way {
    from: Vec2,
    to: Vec2,
    takes: bool,
    /// The movie carries this piece now: it looks what is under it in every frame.
    held: bool,
}

fn at(film: &mut Film, path: &str) -> f32 {
    number(&film.look_up(path)).unwrap_or(0.0) as f32
}

fn there(film: &mut Film, path: &str) -> bool {
    !matches!(film.look_up(path), Value::Undefined | Value::Null)
}

/// Every square of the chess board has a clip `_movie` for a piece, which stands where the piece does.
fn chess_square(x: i32, y: i32) -> String {
    format!("GameController._view._items._array.{y}.{x}")
}

fn chess_pieces(film: &mut Film) -> Vec<taps::Piece> {
    let mut pieces = Vec::new();
    for item in (0..64).map(|i| chess_square(i % 8, i / 8)) {
        if there(film, &format!("{item}._piece.Player.IsWhite")) {
            let clip = format!("{item}._movie");
            pieces.push(taps::Piece { at: root(film, &clip), tall: at(film, &format!("{clip}._height")) });
        }
    }
    pieces
}

fn chess(film: &mut Film) -> Vec<Way> {
    let item = chess_square;
    let place = |film: &mut Film, x, y| root(film, &format!("{}._movie", item(x, y)));
    let mut ways = Vec::new();
    for (x, y) in (0..64).map(|i| (i % 8, i / 8)) {
        let item_ = item(x, y);
        // By color, never by the player: each names the other as its enemy, so a copy of one has no end.
        let mine = film.look_up(&format!("{item_}._piece.Player.IsWhite"));
        if !matches!(mine, Value::Bool(_)) || mine != film.look_up(&format!("{item_}._currentPlayer.IsWhite")) {
            continue;
        }
        let held = there(film, &format!("{item_}._movie.onEnterFrame"));
        for i in 0..at(film, &format!("{item_}._moves._moves.length")).clamp(0.0, 32.0) as i32 {
            let mut side = |name: &str| at(film, &format!("{item_}._moves._moves.{i}.To.{name}")) as i32;
            let to = (side("X"), side("Y"));
            let takes = there(film, &format!("{}._piece.Player.IsWhite", item(to.0, to.1)));
            ways.push(Way { from: place(film, x, y), to: place(film, to.0, to.1), takes, held });
        }
    }
    ways
}

fn checkers(film: &mut Film) -> Vec<Way> {
    let place = |film: &mut Film, spot| {
        ["mBoardView".to_owned(), format!("mBoardView.mSpot{spot}")]
            .iter()
            .map(|clip| Vec2::new(at(film, &format!("_root.{clip}._x")), at(film, &format!("_root.{clip}._y"))))
            .sum()
    };
    let mut ways = Vec::new();
    for spot in 0..32 {
        let piece = format!("game.mBoardProxy.mPieces.{spot}");
        if !there(film, &format!("{piece}.mView.onPress")) {
            continue;
        }
        let held = there(film, &format!("{piece}.mView.onEnterFrame"));
        for (list, takes) in [("mJumpsAllowed", true), ("mMovesAllowed", false)] {
            for i in 0..at(film, &format!("{piece}.{list}.length")).clamp(0.0, 4.0) as i32 {
                let to = at(film, &format!("{piece}.{list}.{i}")) as i32;
                ways.push(Way { from: place(film, spot), to: place(film, to), takes, held });
            }
        }
    }
    ways
}

/// Where a clip of the movie is, by the clips it lies in.
fn place(film: &mut Film, path: &[&str]) -> Vec2 {
    let mut whole = String::new();
    let mut at = Vec2::ZERO;
    for name in path {
        whole = if whole.is_empty() { (*name).into() } else { format!("{whole}.{name}") };
        let mut axis = |axis: &str| number(&film.get(&format!("{whole}.{axis}"))).unwrap_or(0.0) as f32;
        at += Vec2::new(axis("_x"), axis("_y"));
    }
    at
}

/// A tap on the next difference of the round.
fn spot(film: &mut Film) -> Option<Vec<Vec2>> {
    let path = ["game", "mcLevelContainer", "mcLevel"];
    let level = path.join(".");
    if film.get("game.mRunning") != Value::Bool(true) {
        return None;
    }
    let count = number(&film.get(&format!("{level}.mPuzzleItems.length")))? as i32;
    let open = |item: &i32| film.get(&format!("{level}.mPuzzleItems.{item}.mFound")) == Value::Bool(false);
    let item = (0..count.min(16)).find(open)?.to_string();
    let at = place(film, &path) + {
        let mut axis = |axis: &str| number(&film.get(&format!("{level}.mPuzzleItems.{item}.{axis}")));
        Vec2::new(axis("_x")? as f32, axis("_y")? as f32)
    };
    Some(vec![film.point(at)])
}

/// Any number below `most`.
fn chance(most: usize) -> usize {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.subsec_nanos());
    now as usize / 1000 % most.max(1)
}

/// Build four towers of the first kind beside the way and three hammers in its bends, then improve them, the best one
/// first, and build again when nothing is left to improve. Only the first wave is called; the others come by
/// themselves.
fn towers(film: &mut Film) -> Option<Vec<Vec2>> {
    const GAME: &str = "_global.GameClient.td";
    const BUTTONS: [Vec2; 4] =
        [Vec2::new(298.0, 801.0), Vec2::new(371.0, 801.0), Vec2::new(444.0, 801.0), Vec2::new(516.0, 801.0)];
    /// Between the bends of the way on the first map, where a tower reaches the way on both sides.
    const SPOTS: [Vec2; 8] = [
        Vec2::new(617.0, 306.0),
        Vec2::new(635.0, 413.0),
        Vec2::new(503.0, 500.0),
        Vec2::new(781.0, 413.0),
        Vec2::new(781.0, 480.0),
        Vec2::new(781.0, 340.0),
        Vec2::new(503.0, 430.0),
        Vec2::new(660.0, 360.0),
    ];
    /// In the bends, as a hammer does not reach far.
    const BENDS: [Vec2; 3] = [Vec2::new(624.0, 262.0), Vec2::new(508.0, 590.0), Vec2::new(790.0, 585.0)];
    /// The hammer's button on this map.
    const HAMMER: usize = 2;
    const FIRST: usize = 4;
    const ALL: usize = FIRST + BENDS.len();
    let money = number(&film.look_up(&format!("{GAME}.money")))? as f32;
    let built = at(film, &format!("{GAME}.towers.towerArray.length")).clamp(0.0, 100.0) as usize;
    if there(film, &format!("{GAME}.holdingTower._x")) {
        // A place that is taken or on the way is refused, then another one is tried.
        let any = Vec2::new(220.0 + chance(760) as f32, 60.0 + chance(617) as f32);
        let spot = match built {
            0..FIRST => SPOTS[chance(SPOTS.len())],
            FIRST..ALL => BENDS[chance(BENDS.len())],
            _ => any,
        };
        return Some(vec![film.point(spot)]);
    }
    if let Some(help) = help(film, GAME) {
        return Some(vec![film.point(help)]);
    }
    let place = |film: &mut Film, tower: &str| {
        Vec2::new(at(film, &format!("{tower}.xPos")), at(film, &format!("{tower}.yPos")))
    };
    let mut best: Option<(i32, f32, Vec2)> = None;
    for i in 0..built {
        let tower = format!("{GAME}.towers.towerArray.{i}");
        let level = at(film, &format!("{tower}.upgradeLevel")) as i32;
        let busy = at(film, &format!("{tower}.upgradeRemain")) > 0.0;
        let more = level + 1 < at(film, &format!("{tower}.numUpgrades")) as i32;
        if more && !busy && best.is_none_or(|(most, ..)| level > most) {
            let price = at(film, &format!("{tower}.mTowerDataArray.{}.mPrice", level + 1));
            best = Some((level, price, place(film, &tower)));
        }
    }
    let point = match best {
        Some((_, price, tower)) if built >= ALL && price <= money => {
            if place(film, &format!("{GAME}.selectedTower")) == tower {
                arcade::button(arcade::TOWERS, "Upgrade")?
            } else {
                // The map lies ten points inside the movie.
                tower + 10.0
            }
        }
        Some(_) if built >= ALL => return start(film, GAME),
        _ => {
            let map = format!("{GAME}.frGameData.mMapData");
            let kinds = at(film, &format!("{map}.mTowerTypes.length")).clamp(0.0, 4.0) as usize;
            let i = match built {
                0..FIRST => 0,
                FIRST..ALL => HAMMER.min(kinds.saturating_sub(1)),
                _ => chance(kinds),
            };
            let kind = at(film, &format!("{map}.mTowerTypes.{i}")) as i32;
            let rows = at(film, &format!("{map}.mTowerArray.length")).clamp(0.0, 100.0) as i32;
            let price = (0..rows).find_map(|row| {
                let row = format!("{map}.mTowerArray.{row}");
                let same = at(film, &format!("{row}.mTowerId")) as i32 == kind;
                let first = same && at(film, &format!("{row}.mRank")) == 0.0;
                first.then(|| at(film, &format!("{row}.mPrice")))
            });
            if price.is_none_or(|price| price > money) {
                return start(film, GAME);
            }
            BUTTONS[i]
        }
    };
    Some(vec![film.point(point)])
}

/// The button of something that an enemy dropped, while a crowd is on its way.
fn help(film: &mut Film, game: &str) -> Option<Vec2> {
    /// What it is, its place among `PowerUps.powerUps` if it lasts, and its button.
    const HELPS: [(&str, Option<u8>, Vec2); 5] = [
        ("booms", None, Vec2::new(191.0, 550.0)),
        ("powerBoosts", Some(1), Vec2::new(191.0, 493.0)),
        ("defenseBoosts", Some(2), Vec2::new(138.0, 550.0)),
        ("slowDownBoosts", Some(3), Vec2::new(138.0, 435.0)),
        ("currencyBoosts", Some(0), Vec2::new(191.0, 435.0)),
    ];
    const CROWD: f32 = 6.0;
    if at(film, &format!("{game}.numEnemies")) < CROWD {
        return None;
    }
    let mut idle = |i| at(film, &format!("_global.PowerUps.powerUps.{i}.remain")) <= 0.0;
    let ready = HELPS.map(|(_, lasts, _)| lasts.is_none_or(&mut idle));
    let mut helps = HELPS.iter().zip(ready).filter(|(_, ready)| *ready);
    helps.find(|((name, ..), _)| at(film, &format!("{game}.{name}")) > 0.0).map(|((.., button), _)| *button)
}

/// Call the first wave, once the money is spent.
fn start(film: &mut Film, game: &str) -> Option<Vec<Vec2>> {
    let waits = film.look_up(&format!("{game}.gameStarted")) != Value::Bool(true);
    let button = arcade::button(arcade::TOWERS, "Next wave").filter(|_| waits)?;
    Some(vec![film.point(button)])
}

/// Slice from point to point, or stab at one. What strikes is the tip of the sword, which turns with its place.
fn sword(film: &mut Film) -> Option<Do> {
    const SWORD: &str = "GameClient.oRef.oSword.mcRef";
    if !is(film, "bInitStep") || is(film, "bEndRound") || !there(film, &format!("{ROUND}.aLimPts.0.mcRef._x")) {
        return None;
    }
    let (hilt, tip) = (root(film, SWORD), root(film, &format!("{SWORD}.mcAngle.mcLame.mcHit")));
    let foot = Vec2::new(film.size().x * 0.5, film.size().y);
    let angle = |hilt: Vec2| (foot - hilt).to_angle();
    let place = |target: Vec2| {
        let turned = |at: Vec2| Vec2::from_angle(angle(at) - angle(hilt)).rotate(tip - hilt);
        (0..12).fold(target, |at, _| target - turned(at))
    };
    let from = root(film, &format!("{ROUND}.aLimPts.0.mcRef"));
    let to = match film.look_up(&format!("{ROUND}.sMode")) {
        Value::String(mode) if mode == "Slice" => root(film, &format!("{ROUND}.aLimPts.1.mcRef")),
        _ => return Some(Do::Way(vec![film.point(place(from)); 2])),
    };
    let way = (-1..=9).map(|step| from.lerp(to, step as f32 / 8.0));
    Some(Do::Way(way.map(|at| film.point(place(at))).collect()))
}

/// Touch the point that starts it, then go with the note; to the point of the beat a little before its time, as
/// the finger comes two pictures after the look.
fn music(film: &mut Film) -> Option<Do> {
    const START: &str = "GameClient.oRef.mcStartPt";
    /// Milliseconds.
    const EARLY: f64 = 130.0;
    if there(film, &format!("{START}.onRollOver")) {
        let start = root(film, START);
        return Some(Do::Way(vec![film.point(start); 2]));
    }
    let note = format!("{ROUND}.oFlow.mcNote");
    if !there(film, &format!("{note}._x")) {
        return None;
    }
    let beat = format!("{ROUND}.aLimPts.1");
    let time = |film: &mut Film, name: &str| match film.look_up(&format!("{beat}.{name}")) {
        Value::Number(time) => time,
        _ => f64::MAX,
    };
    let soon = time(film, "nCurrentTime") + EARLY > time(film, "nTargetTime");
    let to = root(film, &if soon { format!("{beat}.mcRef") } else { note });
    Some(Do::Hold(film.point(to)))
}

/// Three or more of a kind in a line; best the one with the most to drop out above it.
fn three(film: &mut Film) -> Option<Vec<Vec2>> {
    let tiles = tiles(film)?;
    let mut best = (0, Vec::new());
    for (&cell, &(value, idle)) in &tiles {
        if idle && (KINDS.contains(&value) || value == WILD) {
            follow(&tiles, value, &mut vec![cell], &mut best);
        }
    }
    let power = || tiles.iter().find(|(_, (value, idle))| *idle && POWERS.contains(value)).map(|(cell, _)| vec![*cell]);
    let way = if best.1.is_empty() { power()? } else { best.1 };
    let corner = corner(film);
    Some(way.into_iter().map(|cell| film.point(middle(corner, cell))).collect())
}

fn follow(tiles: &Tiles, kind: i32, way: &mut Vec<Cell>, best: &mut (usize, Vec<Cell>)) {
    const LONGEST: usize = 9;
    if way.len() >= 3 {
        let falls = |&(x, y): &Cell| (0..y).filter(|&up| tiles.get(&(x, up)).is_some_and(|(v, _)| FALLS.contains(v))).count();
        let score = way.iter().map(falls).sum::<usize>() * 10 + way.len();
        if score > best.0 {
            *best = (score, way.clone());
        }
    }
    let (x, y) = way[way.len() - 1];
    for cell in [(x, y + 1), (x + 1, y), (x - 1, y), (x, y - 1)] {
        let Some(&(value, true)) = tiles.get(&cell) else { continue };
        let fits = value == WILD || KINDS.contains(&value) && (kind == WILD || kind == value);
        if way.len() < LONGEST && fits && !way.contains(&cell) {
            way.push(cell);
            follow(tiles, if value == WILD { kind } else { value }, way, best);
            way.pop();
        }
    }
}
