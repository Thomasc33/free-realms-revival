//! The Kart & Demo Derby Garage, first slice (sheet `kart-garage`): the Games row shows the offer
//! with the encounter's Kind at 12, and Go zones the player into `sg_racing_garage`. Kind 12 makes
//! the client start its garage as the room is ready (`00936d00` -> `GarageManager__Start`), so the
//! offer has to be gone by then. That asks for the vehicle (139/1), and the answer builds the kart
//! on the spot. A car on show, in a race or in a derby looks like the captured car
//! `vehicle_looks.json` names for it, or the race's one kart and the derby's one car without a
//! row. Parts require live bag ownership; no retail tier-to-propulsion formula is known.
//! The mechanics' menus open the same offer (`kart_garage.json` gates), the mechanics sell karts
//! and parts (vendors.json), and a kart in the bag becomes a loadout with its kit (`adopt_vehicles`).
use super::*;
use crate::inventory::Inventory;
use crate::kart_gateway::{GarageParts, available_cars, in_bag, usable_car};
use crate::startup_selfdata::SelfData;
use crate::vehicle_parts::{self, DECAL, LOGIN_TAIL, Request, SLOTS, Vehicle};
use std::sync::atomic::{AtomicI32, Ordering};

/// The ContentId of the Games window row (1079). MiniGameData 121 starts nothing else; the row's own
/// id is also a Wildwood race's MiniGameData id, and that race's join key would shut the garage out.
pub(super) const GARAGE_ROW: u32 = 121;
/// (R) The ids the row itself shows, and the race's icon.
const TEXT: [u32; 6] = [393_460, 9_870, 403_317, 1, 0, 0];
/// Locale 407742, for a player with no car.
const NO_CAR: &str = "Entering the garage isn't going to do you much good without a car now, is \
                      it! Come back once you've become a Kart Driver or a Demolition Derby Driver \
                      and the garage will be all yours.";
/// The instance ids a visit takes, out of the other games' ranges.
static NEXT_INSTANCE: AtomicI32 = AtomicI32::new(64_000_001);

#[derive(Clone, Debug)]
pub(super) struct Garage {
    pub(super) return_to: CharacterState,
    pub(super) scene: crate::zone_transition::ZoneTransition,
    parts: GarageParts,
    instance: i32,
    /// The zone-ready packets, once the room has loaded.
    pending: Option<Vec<Vec<u8>>>,
    /// Go was pressed: the player is in the room, not on the offer.
    pub(super) entered: bool,
    /// The type on show, 1 kart or 2 derby; the 139/2 filter is this plus 8.
    showing: u32,
    /// The derby car's definition; empty without derby content, and then there is no derby tab.
    derby: Vec<u8>,
}

/// A race's captured 41/114 as the garage's: Kind 12 and the row's own text. The Kind follows the
/// record's two lists (`EncounterDetailsCommon__ReadRecord`): the race's reads 2, a zero word, then
/// bytes 1, 0, 0; two words on come title, icon, description, difficulty, profile and game type.
fn garage_frame(captured: &[u8], instance: i32, guid: u64) -> io::Result<Vec<u8>> {
    const RACE: [u8; 9] = [2, 0, 0, 0, 0, 0, 0, 0, 1];
    let mut frame = captured.to_vec();
    let kind = (frame.windows(RACE.len()).position(|bytes| bytes == RACE))
        .ok_or_else(|| invalid("the race's details lost their Kind"))?;
    if frame.len() < kind + 19 + 4 * TEXT.len() {
        return Err(invalid("the race's details are cut short"));
    }
    frame[8..12].copy_from_slice(&instance.to_le_bytes());
    frame[32..40].copy_from_slice(&guid.to_le_bytes());
    frame[kind..kind + 4].copy_from_slice(&12_u32.to_le_bytes());
    for (slot, value) in TEXT.iter().enumerate() {
        let at = kind + 19 + slot * 4;
        frame[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(frame)
}

// Each kit part occupies its own stack. Banked records still count toward the save limit.
fn room_for_kit(inventory: &Inventory, vehicle: &Vehicle, held: bool) -> bool {
    let state = inventory.state();
    let needed = vehicle.kit.len() + usize::from(!held);
    state.bag_stacks() + needed <= crate::inventory::BAG_STACKS
        && state.items.len() + needed <= crate::inventory::MAX_ITEMS
}

/// Grants a vehicle's kit, and the vehicle itself unless the bag already holds it; returns the
/// packets and the kit's slots.
fn grant_kit(
    inventory: &mut Inventory,
    vehicle: &Vehicle,
    held: bool,
) -> io::Result<(Vec<Vec<u8>>, [u32; SLOTS])> {
    let mut replies = if held {
        Vec::new()
    } else {
        inventory.grant(0, vehicle.item, 1)?.replies
    };
    let mut slots = [0; SLOTS];
    for &part in &vehicle.kit {
        let grant = inventory.grant(0, part, 1)?;
        let slot = (inventory.definition_slot(part).map(|slot| slot as usize))
            .filter(|slot| *slot < SLOTS)
            .ok_or_else(|| invalid("a kit part has no vehicle slot"))?;
        let (id, _) = *grant
            .granted
            .first()
            .ok_or_else(|| invalid("a kit part was not granted"))?;
        slots[slot] = id as u32;
        replies.extend(grant.replies);
    }
    Ok((replies, slots))
}

impl Gameplay {
    /// A driving job's first car, unless the player has a car of that type. A full bag leaves it
    /// for the next login's repair: a job must not fail on it.
    pub(super) fn grant_first_car(&mut self, job: i32, out: &mut Outcome) {
        let Some(kart) = self.kart_entry.as_mut() else {
            return;
        };
        let Some(item) = kart
            .garage_content()
            .and_then(|garage| garage.first_car(job))
        else {
            return;
        };
        let Some((table, list)) = kart.garage() else {
            return;
        };
        let Some(vehicle) = table.by_item(item) else {
            return;
        };
        let owned = |car: &vehicle_parts::Loadout| {
            table
                .by_item(car.item)
                .is_some_and(|mine| mine.filter == vehicle.filter)
        };
        if list.cars.iter().any(owned) {
            return;
        }
        let mut copies = self
            .inventory
            .state()
            .items
            .iter()
            .filter(|i| i.definition_id == item);
        let held = copies.clone().any(in_bag);
        if !held && copies.next().is_some() {
            return; // A stored vehicle is not a reason to grant another one.
        }
        if !room_for_kit(&self.inventory, vehicle, held) {
            return;
        }
        let mut staged = self.inventory.clone();
        let (replies, slots) = match grant_kit(&mut staged, vehicle, held) {
            Ok(granted) => granted,
            Err(error) => {
                eprintln!("first car {item} not granted: {error}");
                return;
            }
        };
        self.inventory = staged;
        list.add(vehicle, slots);
        out.replies.extend(replies);
        let visible = available_cars(&self.inventory, &table, list);
        out.replies.push(vehicle_parts::refresh(&visible.encode(&table)));
        out.changed = true;
    }

    /// A vehicle item in the bag with no loadout (bought from a mechanic, a quest's reward)
    /// becomes one, with its kit granted: one loadout per vehicle, however many copies the bag
    /// holds. Each car is staged on its own, so a kit that fails half-way grants nothing, and a
    /// full bag leaves that car for the next try.
    pub(super) fn adopt_vehicles(&mut self, out: &mut Outcome, purchased: Option<i32>) {
        let Some((table, list)) = self.kart_entry.as_mut().and_then(|kart| kart.garage()) else {
            return;
        };
        let mut held: std::collections::BTreeSet<i32> = (self.inventory.state().items.iter())
            .filter(|item| in_bag(item))
            .map(|item| item.definition_id)
            .filter(|item| table.by_item(*item).is_some())
            .filter(|item| !list.cars.iter().any(|car| car.item == *item))
            .collect();
        // An older pending reward must not consume the space reserved at checkout.
        let first = purchased.filter(|item| held.remove(item));
        let mut adopted = false;
        for item in first.into_iter().chain(held) {
            let Some(vehicle) = table.by_item(item) else {
                continue;
            };
            if !room_for_kit(&self.inventory, vehicle, true) {
                continue;
            }
            let mut staged = self.inventory.clone();
            match grant_kit(&mut staged, vehicle, true) {
                Ok((replies, slots)) => {
                    self.inventory = staged;
                    list.add(vehicle, slots);
                    out.replies.extend(replies);
                    adopted = true;
                }
                Err(error) => eprintln!("vehicle {item} not adopted: {error}"),
            }
        }
        if adopted {
            out.changed = true;
            let visible = available_cars(&self.inventory, &table, list);
            out.replies.push(vehicle_parts::refresh(&visible.encode(&table)));
        }
    }

    /// Both merchant protocols must reserve the car and its whole kit before charging.
    pub(super) fn vehicle_buy_refusal(&self, item: i32, quantity: u32) -> Option<u32> {
        let kart = self.kart_entry.as_ref()?;
        let vehicle = kart.vehicles()?.by_item(item)?;
        if quantity != 1 {
            return Some(crate::coin_shop::RESULT_INVALID_QUANTITY);
        }
        if kart.state().loadouts.cars.iter().any(|car| car.item == item)
            || self.inventory.state().items.iter().any(|held| held.definition_id == item)
        {
            return Some(crate::coin_shop::RESULT_FAILURE);
        }
        (!room_for_kit(&self.inventory, vehicle, false))
            .then_some(crate::coin_shop::RESULT_SERVICE_UNAVAILABLE)
    }

    /// On entering the world, for a driver from before cars or with a bag that was full.
    pub(super) fn repair_first_cars(&mut self, out: &mut Outcome) {
        let jobs: Vec<i32> = (self.kart_entry.as_ref())
            .and_then(|kart| kart.garage_content())
            .map(|garage| garage.first_cars.iter().map(|car| car.job).collect())
            .unwrap_or_default();
        for job in jobs {
            if (self.profiles.as_ref()).is_some_and(|p| p.state().unlocked.contains(&job)) {
                self.grant_first_car(job, out);
            }
        }
        self.adopt_vehicles(out, None);
    }

    /// The character's vehicles in the self packet, in place of the capture's. Without a vehicle
    /// table, or on a template that does not hold them there, the template stands.
    pub fn write_self_vehicles(&self, data: &mut SelfData) {
        let vehicles = self
            .kart_entry
            .as_ref()
            .and_then(|kart| kart.login_vehicles(&self.inventory));
        if let Some((list, active)) =
            vehicles.filter(|_| vehicle_parts::tail_holds_list(&data.post_effect_tail))
        {
            data.post_effect_tail.splice(LOGIN_TAIL, list);
            data.account.active_vehicle_loadouts = active;
        }
    }

    /// The car on show: 139/2, then its decal, as the rebuild drops it.
    fn vehicle_config(&self) -> Vec<Vec<u8>> {
        let Some(garage) = self.garage.as_ref() else {
            return Vec::new();
        };
        let kart = self.kart_entry.as_ref();
        let chosen = kart.and_then(|kart| kart.owned_choice(&self.inventory, garage.showing));
        // The chosen car's own look, or the race's kart and the derby's car.
        let look = chosen.and_then(|_| kart?.chosen_look(garage.showing));
        let definition = look.as_deref().unwrap_or(match garage.showing {
            2 => &garage.derby,
            _ => &garage.parts.vehicle,
        });
        let id = chosen.map_or(0, |car| car.id);
        let mut out = vec![vehicle_parts::config(definition, id, garage.showing + 8)];
        let decal = chosen.map_or(0, |car| car.slots[DECAL]);
        let item = self
            .inventory
            .state()
            .items
            .iter()
            .find(|item| item.id as u32 == decal);
        if let Some(look) = item.and_then(|item| self.inventory.look(item.definition_id)) {
            out.push(vehicle_parts::decal(&look.texture));
        }
        out
    }

    /// 139/5: every race and derby offer's picker sends this too, so it is saved wherever it comes
    /// from. In the garage it also changes what is on show; the client then asks with 139/1.
    fn select_vehicle(&mut self, id: u32, kind: u32) -> Outcome {
        let mut out = Outcome::default();
        let shown =
            (self.garage.as_ref()).is_none_or(|garage| kind != 2 || !garage.derby.is_empty());
        let Some((table, list)) = self.kart_entry.as_mut().and_then(|kart| kart.garage()) else {
            return out;
        };
        if shown
            && list.cars.iter().any(|car| car.id == id && usable_car(&self.inventory, &table, car))
            && list.select(&table, id, kind)
        {
            out.changed = true;
            if let Some(garage) = self.garage.as_mut() {
                garage.showing = kind;
            }
            // A pick from a race or derby offer's browser rides in that race or derby: the open
            // race entry takes the car until registration, the derby lobby until the start.
            match kind {
                1 => {
                    if let Some(kart) = self.kart_entry.as_mut()
                        && let Err(error) = kart.refresh_look()
                    {
                        eprintln!("kart entry not rebuilt for the chosen car: {error}");
                    }
                }
                _ => {
                    let look = self
                        .kart_entry
                        .as_ref()
                        .and_then(|kart| kart.chosen_look(2));
                    if let Some(derby) = self.derby.as_mut() {
                        derby.apply_player_vehicle(look);
                    }
                }
            }
        }
        out
    }

    /// Writes one slot of the chosen car: 137/2, then the rebuilt car (R: that order).
    fn set_slot(&mut self, slot: u32, item: u32) -> Option<Outcome> {
        let kind = self.garage.as_ref()?.showing;
        let (table, list) = self.kart_entry.as_mut()?.garage()?;
        let id = list.chosen(kind)?.id;
        let car = list.cars.iter_mut().find(|car| car.id == id)?;
        if table.by_item(car.item)?.filter != kind + 8 {
            return None;
        }
        let mut proposed = car.clone();
        *proposed.slots.get_mut(slot as usize)? = item;
        if !usable_car(&self.inventory, &table, &proposed) {
            return None;
        }
        *car = proposed;
        let mut out = Outcome {
            changed: true,
            ..Outcome::default()
        };
        out.replies.push(vehicle_parts::slot_update(id, slot, item));
        out.replies.extend(self.vehicle_config());
        Some(out)
    }

    /// 139/3: a held part, in the slot its definition names, on a vehicle whose classes take it.
    fn fit_part(&mut self, guid: u32) -> Option<Outcome> {
        let item = self.inventory.state().items.iter().find(|item| item.id as u32 == guid)?;
        let slot = u32::try_from(self.inventory.definition_slot(item.definition_id)?).ok()?;
        (slot != 0).then(|| self.set_slot(slot, guid))?
    }

    /// A 139 request from inside the garage; a refused one is answered with nothing.
    fn garage_request(&mut self, request: Request) -> Outcome {
        let answer = match request {
            Request::Config => Some(Outcome {
                replies: self.vehicle_config(),
                ..Outcome::default()
            }),
            Request::Equip(guid) => self.fit_part(guid),
            Request::Remove(slot) if vehicle_parts::removable(slot) => self.set_slot(slot, 0),
            Request::Remove(_) | Request::Select { .. } => None,
        };
        answer.unwrap_or_default()
    }

    /// Offers the garage to `character`, keeping the world pose for the way out.
    pub(super) fn begin_garage(
        &mut self,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let parts = (self
            .kart_entry
            .as_ref()
            .and_then(|kart| kart.garage_parts()))
        .ok_or_else(|| invalid("the garage needs the kart content"))?;
        let [x, y, z] = (self.kart_entry.as_ref())
            .and_then(|kart| kart.garage_content())
            .map(|garage| garage.spawn)
            .ok_or_else(|| invalid("the garage needs kart_garage.json"))?;
        // A kart bought since the last login is a loadout before the browser lists them.
        self.adopt_vehicles(out, None);
        let mut showing = 1;
        if let Some(kart) = self.kart_entry.as_ref()
            && let Some(table) = kart.vehicles()
        {
            let list = available_cars(&self.inventory, table, &kart.state().loadouts);
            if list.is_empty() {
                out.replies.push(chat::system(NO_CAR));
                return Ok(());
            }
            if !list.cars.iter().any(|car| table.by_item(car.item).is_some_and(|v| v.filter == 9)) {
                showing = 2;
            }
        }
        let instance = NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed);
        let mut scene = parts.scene.clone();
        scene.scene = "sg_racing_garage".to_owned();
        scene.position = [x, y, z, 1.0];
        scene.id = instance;
        let guid = character.guid;
        out.replies
            .push(garage_frame(&parts.loading, instance, guid)?);
        let header = |sub: u8| {
            let mut packet = vec![41, 0, sub, 0];
            packet.extend(parts.encounter_id.to_le_bytes());
            packet.extend(instance.to_le_bytes());
            packet
        };
        // The visit has to outlive the staging the Games row runs this in.
        out.changed = true;
        // Go stays on "Loading" until the zone is called ready, so that comes with the offer, and
        // again once the room has loaded. 41/2 waits for Go: sent here, the client quits at once.
        out.replies.push(header(107));
        let pending = Some(vec![header(107)]);
        self.garage = Some(Box::new(Garage {
            return_to: character.clone(),
            scene,
            parts,
            instance,
            pending,
            entered: false,
            showing,
            derby: self
                .derby
                .as_ref()
                .map(|derby| derby.garage_vehicle())
                .unwrap_or_default(),
        }));
        Ok(())
    }

    /// After the room loads: the zone-ready packets, once.
    pub(super) fn garage_loaded(&mut self) -> Option<Vec<Vec<u8>>> {
        let garage = self.garage.as_mut()?;
        garage.entered.then(|| garage.pending.take()).flatten()
    }

    /// A packet while the garage is open (`None` otherwise). Go sends the race's launch pair (the
    /// second clears the activity id) and zones in, 139/1 the vehicle, and the way out zones back
    /// from the room; off the offer there is nowhere to go back from.
    pub(super) fn handle_garage(&mut self, inner: &[u8]) -> io::Result<Option<Outcome>> {
        let request = vehicle_parts::request(inner);
        if let Some(Request::Select { id, kind }) = request {
            return Ok(Some(self.select_vehicle(id, kind)));
        }
        let Some(garage) = self.garage.as_mut() else {
            return Ok(None);
        };
        let mut out = Outcome::default();
        // A race's encounter packets are not ours: each names its instance.
        let ours = |at: usize| inner.get(at..at + 4) == Some(&garage.instance.to_le_bytes()[..]);
        if inner.starts_with(&[41, 0, 108, 0]) {
            if !ours(8) {
                return Ok(None);
            }
            // A repeated Go would zone in again, with no zone-ready left to follow.
            if garage.entered {
                return Ok(Some(out));
            }
            let guid = garage.return_to.guid;
            let launch = garage_frame(&garage.parts.ready, garage.instance, guid)?;
            let mut enter = vec![41, 0, 2, 0];
            enter.extend(garage.parts.encounter_id.to_le_bytes());
            enter.extend(garage.instance.to_le_bytes());
            enter.extend([0; 9]);
            let mut ready = launch.clone();
            let activity = ready.len() - 15;
            ready[activity..activity + 4].fill(0);
            out.replies.extend([launch, enter, ready]);
            out.scene_zoning = Some(garage.scene.clone());
            out.changed = true;
            garage.entered = true;
            return Ok(Some(out));
        }
        if let Some(request) = request.filter(|_| garage.entered) {
            return Ok(Some(self.garage_request(request)));
        }
        if inner.starts_with(&[139, 0]) {
            return Ok(Some(out));
        }
        if (inner.starts_with(&[41, 0, 109, 0]) && ours(8)) || inner == [26, 0, 42, 0] {
            let mut leave = vec![41, 0, 121, 0];
            leave.extend(garage.parts.encounter_id.to_le_bytes());
            leave.extend(garage.instance.to_le_bytes());
            leave.push(0);
            let back = garage.entered.then(|| garage.return_to.clone());
            out.replies.push(leave);
            if let Some(back) = back {
                out.scene_zoning = Some(self.world_zoning(&back)?);
                out.changed = true;
            }
            self.garage = None;
            return Ok(Some(out));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captured(key: &str) -> Vec<u8> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/data/content/kart_entry.json");
        let content: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        serde_json::from_value(content[key].clone()).unwrap()
    }

    /// Both of the race's captured offers take the garage's Kind and text in the same place.
    #[test]
    fn the_garage_rewrites_the_races_offer() {
        for key in ["details_loading", "details_ready"] {
            let race = captured(key);
            let frame = garage_frame(&race, 77, 0x1234).unwrap();
            assert_eq!(frame.len(), race.len(), "{key}");
            assert_eq!(frame[8..12], 77_i32.to_le_bytes());
            assert_eq!(frame[32..40], 0x1234_u64.to_le_bytes());
            let kind = (frame
                .windows(9)
                .position(|w| w == [12, 0, 0, 0, 0, 0, 0, 0, 1]))
            .expect("Kind 12");
            assert_eq!(
                frame[kind + 19..kind + 23],
                393_460_u32.to_le_bytes(),
                "{key}"
            );
            assert_eq!(
                frame[kind + 39..kind + 43],
                0_u32.to_le_bytes(),
                "no game type"
            );
        }
        assert!(garage_frame(&[0; 40], 1, 1).is_err(), "no Kind to rewrite");
    }

    /// A scratch content set: the reference campaign, the release's items and our kart, derby
    /// and vehicle files.
    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
            let path = std::env::temp_dir().join(format!("osfr-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            let reference =
                root.join("../../../lab/references/rust-opening-cooking-original-assets");
            for entry in std::fs::read_dir(reference).unwrap() {
                let file = entry.unwrap().path();
                if file.is_file() {
                    std::fs::copy(&file, path.join(file.file_name().unwrap())).unwrap();
                }
            }
            for name in [
                "inventory.json",
                "item-table.json",
                "item-table-supplement.json",
            ] {
                std::fs::copy(root.join("data/release").join(name), path.join(name)).unwrap();
            }
            for name in [
                "kart_entry.json",
                "vehicles.json",
                "vehicle_looks.json",
                "kart_garage.json",
            ] {
                std::fs::copy(root.join("data/content").join(name), path.join(name)).unwrap();
            }
            Self(path)
        }

        /// A character who has unlocked `jobs`.
        fn game(&self, jobs: &[i32]) -> Gameplay {
            let mut saved = Gameplay::load(&self.0, None).unwrap().state();
            let profiles = saved.profiles.as_mut().unwrap();
            profiles.unlocked.extend(jobs);
            let mut game = Gameplay::load(&self.0, Some(saved)).unwrap();
            game.repair_first_cars(&mut Outcome::default());
            game
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn who() -> CharacterState {
        CharacterState {
            guid: 9,
            zone_id: 1,
            position: [1.0, 2.0, 3.0],
            rotation: [0.0; 3],
        }
    }

    fn list(game: &Gameplay) -> &vehicle_parts::Loadouts {
        &game.kart_entry.as_ref().unwrap().state().loadouts
    }

    fn enter(game: &mut Gameplay) {
        game.begin_garage(&who(), &mut Outcome::default()).unwrap();
        let instance = game.garage.as_ref().unwrap().instance;
        let mut go = vec![41, 0, 108, 0, 0, 0, 0, 0];
        go.extend(instance.to_le_bytes());
        game.handle_garage(&go).unwrap().unwrap();
    }

    fn equip(guid: u32) -> Vec<u8> {
        [&[139, 0, 3, 0], &guid.to_le_bytes()[..]].concat()
    }

    /// A driver gets the car and kit once, however often the repair runs, and a new character
    /// gets nothing and no way in.
    #[test]
    fn a_driver_owns_a_car_and_nobody_else_gets_in() {
        let fixture = Fixture::new("first-car");
        let mut game = fixture.game(&[48]);
        let car = list(&game).cars[0].clone();
        assert_eq!(car.item, 48316);
        assert_eq!(list(&game).active, [car.id, 0]);
        let filled = car.slots.iter().filter(|slot| **slot != 0).count();
        assert_eq!(filled, 6, "chassis to springs");
        let held = |game: &Gameplay, guid: u32| {
            game.inventory
                .state()
                .items
                .iter()
                .any(|item| item.id as u32 == guid)
        };
        assert!(car.slots[..6].iter().all(|guid| held(&game, *guid)));
        let items = game.inventory.state().items.len();
        let mut again = Outcome::default();
        game.repair_first_cars(&mut again);
        assert!(!again.changed && again.replies.is_empty());
        assert_eq!(
            (list(&game).cars.len(), game.inventory.state().items.len()),
            (1, items)
        );

        let mut stranger = fixture.game(&[]);
        assert!(list(&stranger).is_empty());
        let mut out = Outcome::default();
        stranger.begin_garage(&who(), &mut out).unwrap();
        assert!(stranger.garage.is_none() && !out.changed);
        assert_eq!(out.replies.len(), 1, "the refusal");
    }

    /// In the room: 139/1 shows the chosen car, a part of the wrong class or the chassis is
    /// refused, and a shared part goes in and comes out again.
    #[test]
    fn parts_go_in_and_come_out_of_the_chosen_car() {
        let fixture = Fixture::new("parts");
        let mut game = fixture.game(&[48, 49]);
        enter(&mut game);
        let id = list(&game).active[0];
        let config = game
            .handle_garage(&[139, 0, 1, 0])
            .unwrap()
            .unwrap()
            .replies;
        let tail = &config[0][config[0].len() - 8..];
        assert_eq!(tail[..4], id.to_le_bytes());
        assert_eq!(tail[4..], 9_u32.to_le_bytes());

        let chassis = list(&game).cars[0].slots[0];
        assert!(
            game.handle_garage(&equip(chassis))
                .unwrap()
                .unwrap()
                .replies
                .is_empty()
        );
        let derby_part = list(&game).cars[1].slots[1];
        assert!(
            game.handle_garage(&equip(derby_part))
                .unwrap()
                .unwrap()
                .replies
                .is_empty()
        );
        assert!(
            game.handle_garage(&equip(999_999))
                .unwrap()
                .unwrap()
                .replies
                .is_empty()
        );

        let decal = game.inventory.grant(0, 9240, 1).unwrap().granted[0].0 as u32;
        let out = game.handle_garage(&equip(decal)).unwrap().unwrap();
        assert!(out.changed);
        assert_eq!(out.replies[0], vehicle_parts::slot_update(id, 8, decal));
        assert_eq!(out.replies[1][..4], [139, 0, 2, 0]);
        assert_eq!(out.replies[1], config[0], "a decal does not change the vehicle definition");
        assert_eq!(out.replies[2], vehicle_parts::decal("catfood"));
        assert_eq!(list(&game).cars[0].slots[DECAL], decal);

        let remove = |slot: u32| [&[139, 0, 6, 0], &slot.to_le_bytes()[..]].concat();
        assert!(
            game.handle_garage(&remove(1))
                .unwrap()
                .unwrap()
                .replies
                .is_empty(),
            "no None card"
        );
        let out = game.handle_garage(&remove(8)).unwrap().unwrap();
        assert_eq!(out.replies[0], vehicle_parts::slot_update(id, 8, 0));
        assert_eq!(out.replies.len(), 2, "no decal left");
        assert_eq!(list(&game).cars[0].slots[DECAL], 0);
    }

    #[test]
    fn only_bagged_parts_can_replace_the_stock_kit_and_ride_after_login() {
        let fixture = Fixture::new("kart-upgrade-bag");
        // A damaged catalogue row: a racing engine with a tier above the shipped maximum.
        let path = fixture.0.join("item-table-supplement.json");
        let mut table: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut row = table["rows"][0].clone();
        row[0] = serde_json::json!(990_001);
        for (column, value) in [("Class", 75), ("Slot", 1), ("Type", 9), ("Unknown36", 6)] {
            let index = table["columns"]
                .as_array()
                .unwrap()
                .iter()
                .position(|c| c == column)
                .unwrap();
            row[1][index] = serde_json::json!(value);
        }
        table["rows"].as_array_mut().unwrap().push(row);
        std::fs::write(&path, serde_json::to_vec(&table).unwrap()).unwrap();
        let mut game = fixture.game(&[48]);
        let stock = list(&game).cars[0].slots;
        let engine = game.inventory.grant(0, 59_611, 1).unwrap().granted[0].0;
        let turbo = game.inventory.grant(0, 59_622, 1).unwrap().granted[0].0;
        let mut saved = game.state();
        let banked = saved.inventory.items.iter_mut().find(|i| i.id == engine).unwrap();
        banked.stored_count = 1;
        let mut stored = Gameplay::load(&fixture.0, Some(saved)).unwrap();
        enter(&mut stored);
        let refused = stored.handle_garage(&equip(engine as u32)).unwrap().unwrap();
        assert!(!refused.changed && refused.replies.is_empty());
        assert_eq!(list(&stored).cars[0].slots, stock);

        enter(&mut game);
        let invalid = game.inventory.grant(0, 990_001, 1).unwrap().granted[0].0;
        let refused = game.handle_garage(&equip(invalid as u32)).unwrap().unwrap();
        assert!(!refused.changed && refused.replies.is_empty());
        assert_eq!(list(&game).cars[0].slots, stock);
        for (slot, id) in [(1, engine), (2, turbo)] {
            let out = game.handle_garage(&equip(id as u32)).unwrap().unwrap();
            assert_eq!(
                out.replies[0],
                vehicle_parts::slot_update(list(&game).active[0], slot, id as u32)
            );
        }
        let mut restored = Gameplay::load(&fixture.0, Some(game.state())).unwrap();
        assert!(restored.select_vehicle(list(&game).active[0], 1).changed);
        enter(&mut restored);
        assert_eq!(&list(&restored).cars[0].slots[1..3], &[engine as u32, turbo as u32]);
        for &id in &stock[1..3] {
            assert!(restored.handle_garage(&equip(id)).unwrap().unwrap().changed);
        }
        assert_eq!(list(&restored).cars[0].slots, stock);
    }

    #[test]
    fn stale_or_mis_slotted_loadouts_never_reach_the_picker_or_race() {
        let fixture = Fixture::new("kart-stale-loadout");
        let game = fixture.game(&[48, 49]);
        let car = &list(&game).cars[0];
        let derby_engine = list(&game).cars[1].slots[1];
        for bad in [0, car.slots[2], derby_engine, u32::MAX] {
            let mut saved = game.state();
            saved.kart_entry.as_mut().unwrap().loadouts.cars[0].slots[1] = bad;
            let mut restored = Gameplay::load(&fixture.0, Some(saved)).unwrap();
            let kart = restored.kart_entry.as_ref().unwrap();
            let (wire, active) = kart.login_vehicles(&restored.inventory).unwrap();
            assert_eq!(active, [0, list(&game).active[1]]);
            assert_eq!(&wire[4..8], &1_u32.to_le_bytes(), "only the derby car is listed");
            assert!(!restored.select_vehicle(car.id, 1).changed);
            let refused = restored.begin_kart_race(&who()).unwrap();
            assert!(!refused.changed && refused.scene_zoning.is_none());
            assert_eq!(list(&restored).cars[0].slots[1], bad, "the save is not rewritten");
        }
        let mut saved = game.state();
        saved.kart_entry.as_mut().unwrap().loadouts.cars[1].id = car.id;
        assert!(Gameplay::load(&fixture.0, Some(saved)).is_err(), "ambiguous picker ids");
    }

    #[test]
    fn a_derby_seat_rechecks_the_vehicle_and_equipped_instances() {
        let fixture = Fixture::new("derby-owned-car");
        let mut game = fixture.game(&[49]);
        let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        game.derby = crate::derby_gateway::DerbyGateway::load(&content, None).unwrap();
        let car = list(&game).chosen(2).unwrap().clone();
        let seat = |game: &Gameplay| game.derby_seat(9, "Driver".into()).unwrap().look;
        let look = game.kart_entry.as_ref().unwrap().chosen_look(2).unwrap();
        assert_eq!(seat(&game).as_deref(), Some(look.as_slice()));
        let token = game
            .inventory
            .state()
            .items
            .iter()
            .find(|i| i.definition_id == car.item)
            .unwrap()
            .id;
        for id in [token, car.slots[0] as i32, car.slots[2] as i32] {
            let mut stale = game.clone();
            stale.inventory.consume(id, 1).unwrap();
            assert!(!stale.select_vehicle(car.id, 2).changed);
            assert!(seat(&stale).is_none(), "no unowned look for the other drivers");
        }
    }

    /// A race's picker chooses a car outside the garage; only a car of that type counts.
    #[test]
    fn a_choice_is_saved_from_anywhere() {
        let fixture = Fixture::new("select");
        let mut game = fixture.game(&[48, 49]);
        let derby = list(&game).active[1];
        let select = |id: u32, kind: u32| {
            [
                &[139, 0, 5, 0],
                &id.to_le_bytes()[..],
                &kind.to_le_bytes()[..],
            ]
            .concat()
        };
        assert!(
            !game
                .handle_garage(&select(derby, 1))
                .unwrap()
                .unwrap()
                .changed
        );
        assert!(
            game.handle_garage(&select(derby, 2))
                .unwrap()
                .unwrap()
                .changed
        );
        assert!(
            game.handle_garage(&[139, 0, 1, 0]).unwrap().is_none(),
            "no garage, no config"
        );
    }

    #[test]
    fn a_pending_car_waits_for_room_without_displacing_the_paid_kit() {
        let fixture = Fixture::new("pending-kit");
        let mut game = fixture.game(&[]);
        game.inventory.grant(0, 56_983, 1).unwrap();
        for _ in game.inventory.state().bag_stacks()..crate::inventory::BAG_STACKS - 7 {
            game.inventory.grant(0, 60_920, 1).unwrap();
        }
        game.inventory.grant(0, 56_984, 1).unwrap();
        let mut out = Outcome::default();
        game.adopt_vehicles(&mut out, Some(56_984));
        assert_eq!(game.inventory.state().bag_stacks(), crate::inventory::BAG_STACKS);
        assert_eq!(list(&game).cars.len(), 1);
        assert_eq!(list(&game).cars[0].item, 56_984);

        let mut retry = Outcome::default();
        game.grant_first_car(49, &mut retry);
        game.adopt_vehicles(&mut retry, None);
        assert!(!retry.changed && retry.replies.is_empty());
        assert_eq!(game.inventory.state().bag_stacks(), crate::inventory::BAG_STACKS);
        assert_eq!(list(&game).cars.len(), 1);
    }

    /// A kart that reaches the bag by any road (a mechanic's sale, a quest) is a loadout with its
    /// kit the next time the garage looks, once; the garage then shows it with its own look.
    #[test]
    fn a_bought_kart_becomes_a_loadout_and_shows_its_own_look() {
        let fixture = Fixture::new("adopt");
        let mut game = fixture.game(&[48]);
        let items = game.inventory.state().items.len();
        game.inventory.grant(0, 56_984, 1).unwrap();
        let mut out = Outcome::default();
        game.adopt_vehicles(&mut out, None);
        assert!(out.changed);
        assert_eq!(
            out.replies.last().unwrap()[..3],
            [137, 0, 3],
            "the list refresh"
        );
        let blast = list(&game)
            .cars
            .iter()
            .find(|car| car.item == 56_984)
            .unwrap()
            .clone();
        let filled = blast.slots.iter().filter(|slot| **slot != 0).count();
        assert_eq!(filled, 6, "the Blast Speedster's kit");
        // The bag gained the kart and its six parts, no duplicate kart.
        assert_eq!(game.inventory.state().items.len(), items + 7);
        let mut again = Outcome::default();
        game.adopt_vehicles(&mut again, None);
        assert!(!again.changed && list(&game).cars.len() == 2);

        // Chosen, it rides into the garage's 139/2 with the captured speedster definition.
        enter(&mut game);
        let select = [
            &[139, 0, 5, 0],
            &blast.id.to_le_bytes()[..],
            &1_u32.to_le_bytes()[..],
        ]
        .concat();
        assert!(game.handle_garage(&select).unwrap().unwrap().changed);
        let config = game
            .handle_garage(&[139, 0, 1, 0])
            .unwrap()
            .unwrap()
            .replies;
        let body = b"sg_kt_speedster_body_bbec_002.cdt";
        assert!(
            config[0].windows(body.len()).any(|w| w == body),
            "the speedster body"
        );
        assert_eq!(
            game.kart_entry
                .as_ref()
                .unwrap()
                .chosen_look(1)
                .unwrap()
                .len()
                + 16,
            config[0].len()
        );
    }

    /// The chosen cars ride into a race and a derby: the kart's definition replaces the captured
    /// one in front of the 33/11 tail, and the derby service gets the chosen car.
    #[test]
    fn the_chosen_cars_ride_into_the_race_and_the_derby() {
        let fixture = Fixture::new("ride");
        let mut game = fixture.game(&[48, 49]);
        game.inventory.grant(0, 56_984, 1).unwrap();
        game.inventory.grant(0, 56_998, 1).unwrap();
        game.adopt_vehicles(&mut Outcome::default(), None);
        let kart = game.kart_entry.as_mut().unwrap();
        let (table, loadouts) = kart.garage().unwrap();
        let blast = loadouts
            .cars
            .iter()
            .find(|car| car.item == 56_984)
            .unwrap()
            .id;
        let dragon = loadouts
            .cars
            .iter()
            .find(|car| car.item == 56_998)
            .unwrap()
            .id;
        assert!(loadouts.select(&table, blast, 1) && loadouts.select(&table, dragon, 2));
        let look = kart.chosen_look(1).unwrap();
        let (name, _, block) = vehicle_parts::split_definition(&look).unwrap();
        let before = kart.garage_parts().unwrap().vehicle;
        assert_ne!(before, look, "the default kart is another car");

        kart.begin(&who()).unwrap();
        let entry = kart.state().active.as_ref().unwrap().context.session;
        let vehicle = &kart_entry_content(kart).entry_vehicles[0];
        assert_eq!(vehicle.body_asset, name);
        assert_eq!(vehicle.attribute_block[..block.len()], *block);
        assert_eq!(
            vehicle.attribute_block[block.len()..block.len() + 8],
            entry.to_le_bytes(),
            "the owner guid follows the new definition"
        );

        let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let mut derby = crate::derby_gateway::DerbyGateway::load(&content, None)
            .unwrap()
            .unwrap();
        let default = derby.garage_vehicle();
        let chosen = game.kart_entry.as_ref().unwrap().chosen_look(2).unwrap();
        assert_ne!(default, chosen);
        derby.set_player_vehicle(Some(chosen.clone()));
        derby.begin_row(&who(), 0, None).unwrap();
        assert_eq!(derby.player_vehicle(), Some(chosen.as_slice()));
    }

    fn kart_entry_content(
        kart: &crate::kart_gateway::KartGateway,
    ) -> &crate::kart_entry::RaceEntryContent {
        kart.entry_content().expect("an open entry")
    }

    /// A pick in a race offer's browser (139/5 between the offer and the registration) rides in
    /// that race: the 33/11 at registration carries the newly chosen kart. In the derby the lobby's
    /// car follows the pick until the match starts, and no pick means the package's car.
    #[test]
    fn a_pick_in_the_offer_rides_in_that_race_and_derby() {
        let fixture = Fixture::new("pick");
        let mut game = fixture.game(&[48, 49]);
        game.inventory.grant(0, 56_984, 1).unwrap();
        game.adopt_vehicles(&mut Outcome::default(), None);
        let blast = list(&game)
            .cars
            .iter()
            .find(|car| car.item == 56_984)
            .unwrap()
            .id;
        assert_eq!(
            list(&game).active[0],
            list(&game).cars[0].id,
            "the Roadster is chosen"
        );

        // The offer is up (begin), then the browser's pick, then the client registers.
        game.kart_entry.as_mut().unwrap().begin(&who()).unwrap();
        let select = [
            &[139, 0, 5, 0],
            &blast.to_le_bytes()[..],
            &1_u32.to_le_bytes()[..],
        ]
        .concat();
        assert!(game.handle_garage(&select).unwrap().unwrap().changed);
        let kart = game.kart_entry.as_mut().unwrap();
        let session = kart.state().active.as_ref().unwrap().context.session;
        let mut register = vec![33, 0, 9, 0];
        register.extend(session.to_le_bytes());
        register.extend([0; 8]);
        let replies = kart.handle_entry(&register).unwrap();
        let body = b"sg_kt_speedster_body_bbec_002.cdt";
        let created: Vec<&Vec<u8>> = replies
            .iter()
            .filter(|p| p.starts_with(&[33, 0, 11, 0]))
            .collect();
        assert_eq!(created.len(), 1, "one 33/11 for the one entry vehicle");
        assert!(
            created[0].windows(body.len()).any(|w| w == body),
            "the pick rides"
        );
        let look = kart.chosen_look(1).unwrap();
        let (_, _, block) = vehicle_parts::split_definition(&look).unwrap();
        let vehicle = &kart.entry_content().unwrap().entry_vehicles[0];
        assert_eq!(
            vehicle.attribute_block[block.len()..block.len() + 8],
            session.to_le_bytes()
        );

        // After registration a pick waits for the next race: the entry keeps the speedster.
        let roadster = list(&game).cars[0].id;
        let back = [
            &[139, 0, 5, 0],
            &roadster.to_le_bytes()[..],
            &1_u32.to_le_bytes()[..],
        ]
        .concat();
        assert!(game.handle_garage(&back).unwrap().unwrap().changed);
        let vehicle = &game
            .kart_entry
            .as_ref()
            .unwrap()
            .entry_content()
            .unwrap()
            .entry_vehicles[0];
        assert_eq!(vehicle.body_asset, "sg_kt_speedster_body_bbec_002.cdt");

        let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let mut derby = crate::derby_gateway::DerbyGateway::load(&content, None)
            .unwrap()
            .unwrap();
        let default = derby.garage_vehicle();
        assert!(
            !derby.apply_player_vehicle(Some(vec![1, 2, 3])),
            "no lobby yet"
        );
        derby.begin_row(&who(), 0, None).unwrap();
        assert_eq!(derby.player_vehicle(), Some(default.as_slice()));
        let dragon = vehicle_parts::Looks::load(&content)
            .unwrap()
            .unwrap()
            .definition(56_998)
            .unwrap()
            .to_vec();
        assert!(derby.apply_player_vehicle(Some(dragon.clone())));
        assert_eq!(derby.player_vehicle(), Some(dragon.as_slice()));
        assert!(
            derby.apply_player_vehicle(None),
            "a car with no look row is the package's"
        );
        assert_eq!(derby.player_vehicle(), Some(default.as_slice()));
    }

    /// Two copies of one kart in the bag make one loadout and one kit; a second copy is then
    /// something the mechanic refuses to sell.
    #[test]
    fn copies_of_a_kart_adopt_once_and_a_mechanic_sells_no_second() {
        let fixture = Fixture::new("copies");
        let mut game = fixture.game(&[48]);
        assert_eq!(game.vehicle_buy_refusal(56_984, 1), None);
        // A kart stacks to one: two copies are two grants (a quest and a sale, say).
        game.inventory.grant(0, 56_984, 1).unwrap();
        game.inventory.grant(0, 56_984, 1).unwrap();
        let items = game.inventory.state().items.len();
        let mut out = Outcome::default();
        game.adopt_vehicles(&mut out, None);
        assert!(out.changed);
        let blasts = list(&game)
            .cars
            .iter()
            .filter(|car| car.item == 56_984)
            .count();
        assert_eq!(blasts, 1, "one loadout for two copies");
        assert_eq!(game.inventory.state().items.len(), items + 6, "one kit");
        for item in [56_984, 48_316] {
            assert_eq!(game.vehicle_buy_refusal(item, 1), Some(crate::coin_shop::RESULT_FAILURE));
        }
        assert_eq!(game.vehicle_buy_refusal(59_654, 1), None, "a part is not a vehicle");
    }

    /// The login list has the character's car, in the place the template's six were.
    #[test]
    fn the_self_packet_carries_the_characters_list() {
        let fixture = Fixture::new("login");
        let game = fixture.game(&[48]);
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/data/content/startup/self_data.json"
        );
        let mut data: SelfData =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let template = data.post_effect_tail.clone();
        game.write_self_vehicles(&mut data);
        let (list, active) = game.kart_entry.as_ref().unwrap().login_vehicles(&game.inventory).unwrap();
        assert_eq!(data.account.active_vehicle_loadouts, active);
        let tail = &data.post_effect_tail;
        let end = LOGIN_TAIL.start + list.len();
        assert_eq!(tail[..LOGIN_TAIL.start], template[..LOGIN_TAIL.start]);
        assert_eq!(tail[LOGIN_TAIL.start..end], list);
        assert_eq!(tail[end..], template[LOGIN_TAIL.end..]);
    }
}
