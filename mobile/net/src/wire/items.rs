//! What the player owns, wears and has in the item bar, and the jobs they wear it for.
//!
//! [`Items`] is one table that every feature may keep for itself: name [`Items::WANTS`] among the
//! feature's wanted messages, hand each to [`Items::read`], call [`Items::reset`] when the
//! connection is lost, and read the public fields. It holds only what the server said, so two
//! copies always agree. Names and descriptions are ids for [`crate::text`]; icons are image sets.
//!
//! ```ignore
//! let stack = self.items.stacks.get(&id)?;              // one bag entry, by its own number
//! let (name, icon) = (self.items.name(stack.item), self.items.icon(stack.item));
//! game.send(&items::wear(stack.id, self.items.job, slot));
//! ```
use super::{Op, Reader, Writer};
use osfr_tools::{
    inventory::{InventoryItem, missing_models},
    item_bar::use_wire::{self, ImmediateActivation, Target},
    startup_selfdata::try_parse_self,
    startup_world::NpcAttachment,
};
use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

/// The item bar's number among the client's action bars, and its length.
const BAR: i32 = use_wire::ITEM_ACTION_BAR_ID;
pub const BAR_SLOTS: usize = 4;
/// The server's own bounds: `inventory::MAX_CATALOGUE_ROWS` and the 4,096 records of a bag.
const MAX_DEFINITIONS: usize = 65_536;
const MAX_STACKS: usize = 4_096;
/// (R) The game has 27 jobs.
const MAX_JOBS: usize = 256;

/// Slots of an outfit, numbered as in the client's `EquipmentSlotDefinitions.txt`.
pub mod slot {
    pub const HEAD: i32 = 1;
    pub const HANDS: i32 = 2;
    pub const CHEST: i32 = 3;
    pub const LEGS: i32 = 4;
    pub const FEET: i32 = 5;
    pub const SHOULDERS: i32 = 6;
    pub const WEAPON: i32 = 7;
    pub const COSTUME: i32 = 17;
    /// Every slot, in the order a player reads them.
    pub const ALL: std::ops::RangeInclusive<i32> = HEAD..=COSTUME;

    /// Its name, an id for [`crate::text`].
    pub fn name(slot: i32) -> i32 {
        match slot {
            1 => 16359,
            2 => 16368,
            3 => 16360,
            4 => 16361,
            5 => 16369,
            6 => 16364,
            7 => 16370,
            8 => 76329,
            9 => 76341,
            11..=16 => 101690 + slot - 11,
            17 => 5381,
            _ => 0,
        }
    }

    /// Whether it may be empty: the body under Chest and Legs has no picture, so the server only
    /// swaps those.
    pub fn may_be_empty(slot: i32) -> bool {
        !matches!(slot, CHEST | LEGS)
    }

    /// `inventory::SHARED_SLOTS`: accessories, shards and the costume.
    pub fn of_every_job(slot: i32) -> bool {
        (8..=COSTUME).contains(&slot)
    }

    /// The rank a job needs for the slot itself (`inventory::slot_min_rank`).
    pub fn rank(slot: i32) -> i32 {
        match slot {
            14 => 10,
            15 => 20,
            _ => 0,
        }
    }
}

/// What an item is. One per kind of item, whoever owns it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Definition {
    pub id: i32,
    pub name: i32,
    pub description: i32,
    pub icon: i32,
    pub icon_tint: i32,
    /// What a shop asks for it, before a member's discount.
    pub price: u32,
    /// What a shop pays for it. See [`Definition::sells`].
    pub worth: u32,
    pub class: i32,
    /// The [`slot`] it is worn in; 0 = not worn.
    pub slot: i32,
    pub no_trade: bool,
    pub no_sale: bool,
    pub model: String,
    /// The names of the model's textures and of the part that takes a colour.
    pub texture: String,
    pub tint_alias: String,
    /// Whether it comes in several colours; which ones is up to the shop.
    pub tintable: bool,
    /// What glows about it when it is worn, 0 for nothing.
    pub effect: i32,
    /// 1 for boys only, 2 for girls only, else for everyone.
    pub gender: i32,
    /// The client's item type; 12 is a style card.
    pub kind: i32,
    pub category: i32,
    pub members_only: bool,
    pub power: i32,
    pub min_rank: i32,
    /// 0 to 3, as in the client's `ItemRarityDefinitions.txt`.
    pub rarity: i32,
    /// What using it does, 0 for nothing.
    pub ability: i32,
    pub single_use: bool,
    /// 0 or less = no limit.
    pub max_stack: i32,
    pub member_discount: u32,
    /// By item type, a recipe or a housing piece for example.
    pub params: [i32; 3],
}

impl Definition {
    /// Whether a shop takes it, as the client's `CanSellItem` (`00cf08d0`) decides.
    pub fn sells(&self) -> bool {
        !self.no_sale && self.worth > 0
    }

    /// Whether a pet wears or uses it: the classes of dogs, of cats and of both (`pets.json`,
    /// `item_classes`) that no job has.
    pub fn for_pets(&self) -> bool {
        matches!(self.class, 31 | 61 | 73)
    }

    /// Whether it is made for this body, 1 boy, 2 girl.
    pub fn fits(&self, gender: i32) -> bool {
        !self.for_pets() && (!matches!(self.gender, 1 | 2) || gender == 0 || self.gender == gender)
    }

    /// Whether it may go into the item bar: food, potions and what else has an ability. (R) The
    /// server refuses the few it has no rule for.
    pub fn usable(&self) -> bool {
        self.slot == 0 && (self.class == use_wire::CONSUMABLE_CLASS || self.ability != 0)
    }

    /// What this player pays for one (`Inventory::definition_purchase_price`).
    pub fn price_for(&self, member: bool) -> u32 {
        match self.member_discount {
            off @ 1..=100 if member => (self.price as f32 * (1.0 - off as f32 * 0.01)) as u32,
            _ => self.price,
        }
    }
}

impl Definition {
    /// How it looks on a body, in the item's own colour when `tint` is 0; nothing if it is not worn
    /// or has no model (`inventory::attachment_row`).
    pub fn worn_look(&self, tint: i32) -> Option<NpcAttachment> {
        (self.slot != 0 && !self.model.is_empty()).then(|| NpcAttachment {
            model_name: self.model.clone(),
            texture_alias: self.texture.clone(),
            tint_alias: self.tint_alias.clone(),
            tint_id: if tint == 0 { self.icon_tint } else { tint },
            composite_effect_id: self.effect,
            slot: self.slot,
        })
    }
}

/// One entry of the bag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stack {
    /// This entry's own number, which every request names.
    pub id: i32,
    /// Its [`Definition`].
    pub item: i32,
    pub tint: i32,
    /// All of them, with those in the bank.
    pub count: u32,
    pub banked: u32,
    /// Those that were used up but still count, as a bought bank upgrade is.
    pub spent: u32,
    /// When a rented item goes back, in the server's time.
    pub rented_until: Option<i64>,
}

impl Stack {
    /// How many are in the bag, not in the bank and not used up (`InventoryItem::spendable`).
    pub fn at_hand(&self) -> u32 {
        self.count.saturating_sub(self.banked).saturating_sub(self.spent)
    }
}

/// A job the player has learned, with what they wear in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Job {
    pub id: i32,
    pub name: i32,
    pub description: i32,
    /// One image, unlike an item's.
    pub icon: i32,
    pub badge: i32,
    pub members_only: bool,
    /// The item classes it may wear, besides those for every job.
    pub classes: Vec<i32>,
    /// The slots it has, besides those of every job ([`slot::of_every_job`]).
    pub slots: Vec<i32>,
    pub rank: i32,
    /// Of the way to the next rank.
    pub percent: i32,
    /// Slot to [`Stack::id`].
    pub worn: BTreeMap<i32, i32>,
}

/// One place of the item bar. Empty when `icon` and `name` are 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarSlot {
    pub icon: i32,
    pub tint: i32,
    pub name: i32,
    pub count: i32,
    pub enabled: bool,
    /// The whole wait after a use, in milliseconds.
    pub refresh: u32,
    ready: Option<Instant>,
}

impl BarSlot {
    pub fn is_empty(&self) -> bool {
        self.icon == 0 && self.name == 0
    }

    /// How much of the wait after a use is left, 1 to 0.
    pub fn wait(&self) -> f32 {
        let left = self.ready.map_or(Duration::ZERO, |ready| ready.saturating_duration_since(Instant::now()));
        (left.as_secs_f32() * 1000.0 / self.refresh.max(1) as f32).clamp(0.0, 1.0)
    }
}

/// What the player owns, wears and can do. See the top of this file.
#[derive(Clone, Debug, Default)]
pub struct Items {
    pub coins: u32,
    /// The bag and the bank, by [`Stack::id`].
    pub stacks: BTreeMap<i32, Stack>,
    pub definitions: HashMap<i32, Definition>,
    pub jobs: BTreeMap<i32, Job>,
    /// The present job.
    pub job: i32,
    pub bar: [BarSlot; BAR_SLOTS],
    /// Places used in the bank and places there are, once the server has said so.
    pub bank: Option<(u32, u32)>,
    /// 1 boy, 2 girl.
    pub gender: i32,
    /// The player model, 0 until the server has said it.
    pub body: i32,
    pub member: bool,
    /// Counts every change, for a feature that keeps a sorted list.
    pub version: u64,
}

impl Items {
    /// The messages this table is made of.
    pub const WANTS: [Op; 15] = [
        Op::Family(12),
        Op::Kind(35, 34),
        Op::Kind(35, 37),
        Op::Kind(38, 2),
        Op::Kind(38, 3),
        Op::Kind(38, 4),
        Op::Kind(38, 5),
        Op::Kind(38, 6),
        Op::Kind(38, 14),
        Op::Kind(38, 15),
        Op::Kind(38, 18),
        Op::Kind(38, 19),
        Op::Kind(38, 21),
        Op::Kind(38, 25),
        Op::Kind(38, 31),
    ];

    /// The connection was lost: nothing of it is true any more.
    pub fn reset(&mut self) {
        *self = Self { version: self.version + 1, ..Self::default() };
    }

    /// Take in a message. False when it is not one of [`Self::WANTS`] or not whole; then nothing
    /// has changed.
    pub fn read(&mut self, message: &[u8]) -> bool {
        let read = self.take_in(message).is_some();
        self.version += u64::from(read);
        read
    }

    fn take_in(&mut self, message: &[u8]) -> Option<()> {
        let mut r = Reader(message);
        match (r.u16()?, message.get(2..4)?) {
            (12, _) => self.own_record(message)?,
            (35, [34, 0]) => {
                r.skip(6)?;
                let length = r.u32()? as usize;
                let record = definition(&mut Reader(r.take(length)?))?;
                self.define([record]);
            }
            (35, [37, 0]) => {
                r.skip(2)?;
                let length = r.u32()? as usize;
                let mut r = Reader(r.take(length)?);
                let count = r.u32().filter(|count| *count as usize <= MAX_DEFINITIONS)?;
                let records = (0..count).map(|_| definition(&mut r)).collect::<Option<Vec<_>>>()?;
                self.define(records);
            }
            (38, [2, 0]) => {
                r.skip(2)?;
                let length = r.u32()? as usize;
                let mut r = Reader(r.take(length)?);
                let (new, record) = (stack(&mut r)?, definition(&mut r)?);
                self.define([record]);
                if self.stacks.len() < MAX_STACKS || self.stacks.contains_key(&new.id) {
                    self.stacks.insert(new.id, new);
                }
            }
            (38, [3, 0]) => {
                r.skip(2)?;
                let (id, count) = (r.i32()?, r.u32()?);
                r.skip(4)?;
                let spent = r.i32()?.max(0) as u32;
                let (banked, until) = (r.u32()?, r.u64()? as i64);
                let stack = self.stacks.get_mut(&id)?;
                (stack.count, stack.banked, stack.spent) = (count, banked, spent);
                stack.rented_until = (until != 0).then_some(until);
            }
            (38, [4, 0]) => {
                r.skip(2)?;
                let id = r.i32()?;
                self.stacks.remove(&id)?;
                for job in self.jobs.values_mut() {
                    job.worn.retain(|_, worn| *worn != id);
                }
            }
            (38, [5, 0]) => {
                r.skip(2)?;
                let id = r.i32()?;
                // `inventory::write_attachment`: model, texture and tint names, tint, effect, slot.
                for _ in 0..3 {
                    r.word()?;
                }
                r.skip(8)?;
                let (slot, job) = (r.i32()?, r.i32()?);
                let worn = &mut self.jobs.get_mut(&job)?.worn;
                slot::ALL.contains(&slot).then(|| worn.insert(slot, id))?;
            }
            (38, [6, 0]) => {
                r.skip(2)?;
                let (slot, job) = (r.i32()?, r.i32()?);
                self.jobs.get_mut(&job)?.worn.remove(&slot);
            }
            (38, [14, 0]) => {
                r.skip(2)?;
                let (job, rank, percent) = (r.i32()?, r.i32()?, r.i32()?);
                let job = self.jobs.get_mut(&job)?;
                (job.rank, job.percent) = (rank, percent);
            }
            (38, [15 | 21, 0]) => {
                r.skip(2)?;
                let length = r.u32()? as usize;
                let mut record = Reader(r.take(length)?);
                let mut new = job(&mut record)?;
                (new.slots, new.worn) = worn(&mut record)?;
                if self.jobs.len() >= MAX_JOBS && !self.jobs.contains_key(&new.id) {
                    return None;
                }
                if message[2] == 21 {
                    self.job = new.id;
                }
                self.jobs.insert(new.id, new);
            }
            (38, [18, 0]) => {
                r.skip(2)?;
                let (job, rank) = (r.i32()?, r.i32()?);
                self.jobs.get_mut(&job)?.rank = rank;
            }
            (38, [19, 0]) => {
                r.skip(2)?;
                self.coins = r.i32()?.max(0) as u32;
            }
            (38, [25, 0]) => {
                let new = use_wire::decode_slot_update(message).filter(|new| new.bar == BAR)?;
                let slot = self.bar.get_mut(usize::try_from(new.slot).ok()?)?;
                let wait = u64::try_from(new.recast_remaining_ms(0)).unwrap_or(0);
                *slot = if new.is_empty {
                    BarSlot::default()
                } else {
                    BarSlot {
                        icon: new.icon,
                        tint: new.icon_tint,
                        name: new.name,
                        count: new.quantity,
                        enabled: new.server_enabled,
                        refresh: new.total_refresh_time.max(0) as u32,
                        ready: (wait > 0).then(|| Instant::now() + Duration::from_millis(wait)),
                    }
                };
            }
            (38, [31, 0]) => {
                r.skip(2)?;
                self.bank = Some((r.u32()?, r.u32()?));
            }
            _ => return None,
        }
        Some(())
    }

    /// The whole player, sent on every arrival.
    fn own_record(&mut self, message: &[u8]) -> Option<()> {
        // The server's own reader wants the tunnel's seven bytes back.
        let length = u32::try_from(message.len()).ok()?;
        let me = try_parse_self(&[&[5, 0, 1], &length.to_le_bytes()[..], message].concat()).ok()?;
        let mut jobs = BTreeMap::new();
        for profile in me.jobs.profiles.iter().take(MAX_JOBS) {
            let record = [&profile.map_key.to_le_bytes(), &profile.opaque_before_equipment_without_key[..]].concat();
            let mut new = job(&mut Reader(&record))?;
            let mine = me.inventory.equipment.iter().filter(|row| row.profile_id == new.id && row.item_id != 0);
            new.worn = mine.map(|row| (row.slot, row.item_id)).collect();
            let rows = me.inventory.equipment.iter().filter(|row| row.profile_id == new.id);
            new.slots = rows.map(|row| row.slot).collect();
            jobs.insert(new.id, new);
        }
        let stacks = me.inventory.items.iter().take(MAX_STACKS).map(from_server);
        self.stacks = stacks.map(|stack| (stack.id, stack)).collect();
        self.bar = Default::default();
        for slot in me.action_bars.iter().filter(|bar| bar.key == BAR as u32).flat_map(|bar| &bar.slots) {
            // The row is the last 51 bytes of a 38/25, after the bar and the slot.
            let head = [&[38, 0, 25, 0][..], &BAR.to_le_bytes(), &slot.key.to_le_bytes()].concat();
            self.take_in(&[&head[..], &slot.fields].concat());
        }
        (self.jobs, self.job) = (jobs, me.jobs.active_profile_id as i32);
        (self.coins, self.gender) = (me.inventory.coins, me.gender as i32);
        self.body = me.identity.model as i32;
        self.member = me.account.membership_status != 0;
        Some(())
    }

    fn define(&mut self, records: impl IntoIterator<Item = Definition>) {
        for record in records {
            if self.definitions.len() < MAX_DEFINITIONS || self.definitions.contains_key(&record.id) {
                self.definitions.insert(record.id, record);
            }
        }
    }

    /// What a bag entry is.
    pub fn what(&self, stack: i32) -> Option<&Definition> {
        self.definitions.get(&self.stacks.get(&stack)?.item)
    }

    /// An item's name in the player's language.
    pub fn name(&self, item: i32) -> String {
        let name = self.definitions.get(&item).and_then(|what| crate::text(what.name));
        name.unwrap_or_else(|| format!("Item {item}"))
    }

    /// An item's image set.
    pub fn icon(&self, item: i32) -> i32 {
        self.definitions.get(&item).map_or(0, |what| what.icon)
    }

    /// How many of an item are at hand, in every entry of the bag together.
    pub fn owned(&self, item: i32) -> u32 {
        let mine = self.stacks.values().filter(|stack| stack.item == item);
        mine.fold(0, |sum, stack| sum.saturating_add(stack.at_hand()))
    }

    /// The bag entry worn in a slot of the present job.
    pub fn worn(&self, slot: i32) -> Option<&Stack> {
        self.stacks.get(self.jobs.get(&self.job)?.worn.get(&slot)?)
    }

    /// Whether the present job wears this bag entry.
    pub fn is_worn(&self, stack: i32) -> bool {
        self.jobs.get(&self.job).is_some_and(|job| job.worn.values().any(|worn| *worn == stack))
    }

    /// The job that wears this bag entry, the present one or another. A shop takes no such thing.
    pub fn worn_by(&self, stack: i32) -> Option<&Job> {
        self.jobs.values().find(|job| job.worn.values().any(|worn| *worn == stack))
    }

    /// The game has no model of this item for the player's body: it is not offered, and the server
    /// neither sells it nor lets it be worn.
    pub fn lacks_model(&self, item: i32) -> bool {
        let model = self.definitions.get(&item).map(|what| what.model.as_str());
        missing_models::lacks(item, model, self.body)
    }

    /// Why the player cannot wear this item in the present job, or nothing. The server decides
    /// again (`inventory::ineligible`, `Profile::fits`).
    pub fn cannot_wear(&self, item: i32) -> Option<String> {
        /// `inventory::ANY_JOB_CLASSES`.
        const ANY_JOB: [i32; 8] = [0, 69, 144, 157, 158, 161, 162, 173];
        /// Places that two jobs have although their records do not list them
        /// (`inventory::load`, "can outgrow the captured rows"): the Brawler's shoulders and a head.
        const UNLISTED: [(i32, i32); 2] = [(43, slot::SHOULDERS), (35, slot::HEAD)];
        let (Some(what), Some(job)) = (self.definitions.get(&item), self.jobs.get(&self.job)) else {
            return Some("Nothing is known about this item yet.".into());
        };
        let listed = job.slots.is_empty() || job.slots.contains(&what.slot) || UNLISTED.contains(&(job.id, what.slot));
        let rank = what.min_rank.max(slot::rank(what.slot));
        if what.for_pets() {
            Some("This is for a pet.".into())
        } else if !slot::ALL.contains(&what.slot) {
            Some("This cannot be worn.".into())
        } else if !ANY_JOB.contains(&what.class) && !job.classes.contains(&what.class) {
            Some("This is for another job.".into())
        } else if !slot::of_every_job(what.slot) && !listed {
            Some("Your job has no place for this.".into())
        } else if !what.fits(self.gender) {
            Some(if what.gender == 1 { "Only boys can wear this." } else { "Only girls can wear this." }.into())
        } else if self.lacks_model(item) {
            Some(missing_models::MESSAGE.into())
        } else if job.rank < rank {
            Some(format!("This needs rank {rank} in your job."))
        } else if what.members_only && !self.member {
            Some("Only members can wear this.".into())
        } else {
            None
        }
    }
}

fn from_server(item: &InventoryItem) -> Stack {
    Stack {
        id: item.id,
        item: item.definition_id,
        tint: item.tint,
        count: item.count,
        spent: item.consumed_count,
        // `InventoryItem::record_tail`: on the wire this is what the bank holds.
        banked: item.ability_count.max(0) as u32,
        rented_until: item.rental.as_ref().map(|rental| rental.expiration),
    }
}

/// An item record of 38/2, as `startup_selfdata::parse_inventory_item` reads it.
fn stack(r: &mut Reader) -> Option<Stack> {
    let (item, tint, id, count) = (r.i32()?, r.i32()?, r.i32()?, r.u32()?);
    let spent = r.i32()?.max(0) as u32;
    r.skip(4)?;
    let rented_until = match r.take(1)? {
        [0] => None,
        _ => {
            let until = r.u64()? as i64;
            r.skip(8)?;
            Some(until)
        }
    };
    let banked = r.i32()?.max(0) as u32;
    r.skip(1)?;
    Some(Stack { id, item, tint, count, banked, spent, rented_until })
}

/// A definition record, in the order of `inventory_item_table::Row::wire`.
fn definition(r: &mut Reader) -> Option<Definition> {
    let flag = |r: &mut Reader| r.take(1).map(|byte| byte[0] != 0);
    let (id, name, description, icon, icon_tint) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    r.skip(8)?;
    let (price, class) = (r.i32()?.max(0) as u32, r.i32()?);
    r.skip(4)?;
    let slot = r.i32()?;
    let (no_trade, no_sale) = (flag(r)?, flag(r)?);
    let (model, texture) = (r.word()?, r.word()?);
    let (gender, kind, category) = (r.i32()?, r.i32()?, r.i32()?);
    let members_only = flag(r)?;
    r.skip(1 + 4)?;
    let effect = r.i32()?;
    let (power, min_rank, rarity) = (r.i32()?, r.i32()?, r.i32()?);
    let ability = r.i32()?;
    r.skip(4)?;
    let single_use = flag(r)?;
    let max_stack = r.i32()?;
    let (tintable, tint_alias) = (flag(r)?, r.word()?);
    r.skip(1)?;
    let member_discount = r.u32()?;
    r.skip(12)?;
    let worth = r.i32()?.max(0) as u32;
    let params = [r.i32()?, r.i32()?, r.i32()?];
    let stats = r.u32()? as usize;
    r.skip(stats.checked_mul(17)?)?;
    let abilities = r.u32()? as usize;
    r.skip(abilities.checked_mul(16)?)?;
    Some(Definition {
        id,
        name,
        description,
        icon,
        icon_tint,
        price,
        worth,
        class,
        slot,
        no_trade,
        no_sale,
        model,
        texture,
        tint_alias,
        tintable,
        effect,
        gender,
        kind,
        category,
        members_only,
        power,
        min_rank,
        rarity,
        ability,
        single_use,
        max_stack,
        member_discount,
        params,
    })
}

/// A job record up to its outfit (`startup_selfdata::parse_profile`, client `00911d60`).
fn job(r: &mut Reader) -> Option<Job> {
    let (id, name, description) = (r.i32()?, r.i32()?, r.i32()?);
    r.skip(4)?;
    let icon = r.i32()?;
    r.skip(4)?;
    let badge = r.i32()?;
    r.skip(4)?;
    let members_only = r.take(1)?[0] != 0;
    r.skip(4)?;
    let count = r.u32()? as usize;
    let classes = r.take(count.checked_mul(12)?)?.chunks_exact(12);
    let classes = classes.map(|row| i32::from_le_bytes([row[4], row[5], row[6], row[7]])).collect();
    r.skip(1 + 8 + 1 + 4)?;
    let (rank, percent) = (r.i32()?, r.i32()?);
    r.skip(12)?;
    Some(Job { id, name, description, icon, badge, members_only, classes, slots: Vec::new(), rank, percent, worn: BTreeMap::new() })
}

/// The outfit that follows a job record: every slot of the job, and what is in it.
fn worn(r: &mut Reader) -> Option<(Vec<i32>, BTreeMap<i32, i32>)> {
    let count = r.u32()? as usize;
    let mut rows = Reader(r.take(count.checked_mul(12)?)?);
    let (mut slots, mut out) = (Vec::new(), BTreeMap::new());
    for _ in 0..count {
        let (slot, id) = (rows.i32()?, rows.i32()?);
        rows.skip(4)?;
        slots.push(slot);
        if id != 0 {
            out.insert(slot, id);
        }
    }
    Some((slots, out))
}

/// Ask what an item is; [`Items::read`] takes the answer.
pub fn describe(item: i32) -> Vec<u8> {
    Writer::new(35, 34).i32(item).i32(0).done()
}

/// Wear a bag entry in a job, in the slot its [`Definition`] names.
pub fn wear(stack: i32, job: i32, slot: i32) -> Vec<u8> {
    Writer::new(42, 3).i32(stack).i32(job).i32(slot).done()
}

pub fn take_off(slot: i32, job: i32) -> Vec<u8> {
    Writer::new(42, 2).i32(slot).i32(job).done()
}

/// Put a bag entry into a place of the item bar; 0 empties the place.
pub fn put_in_bar(place: usize, stack: i32) -> Vec<u8> {
    use_wire::encode_item_action_bar_assign(place as i32, stack).to_vec()
}

/// Use what is in a place of the item bar.
pub fn use_bar(place: usize, me: u64) -> Vec<u8> {
    use_wire::encode_client_request_start_ability(BAR, place as i32, Target::Guid(me))
}

/// Ask what using a bag entry would do; the answer is [`may_use`].
pub fn ask_use(stack: i32) -> Vec<u8> {
    use_wire::encode_immediate_activation(ImmediateActivation::Check, stack).to_vec()
}

/// The answer to [`ask_use`]: a question to put to the player before [`use_now`].
pub const MAY_USE: Op = Op::Kind(38, 30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MayUse {
    pub stack: i32,
    /// Ids for [`crate::text`].
    pub title: i32,
    pub body: i32,
    pub allowed: bool,
}

pub fn may_use(message: &[u8]) -> Option<MayUse> {
    if !MAY_USE.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let stack = r.i32()?;
    r.skip(8)?;
    Some(MayUse { stack, title: r.i32()?, body: r.i32()?, allowed: r.take(1)?[0] != 0 })
}

/// Use the bag entry of the last [`ask_use`].
pub fn use_now(stack: i32) -> Vec<u8> {
    use_wire::encode_immediate_activation(ImmediateActivation::Use, stack).to_vec()
}

/// Use a style card.
pub fn use_card(stack: i32) -> Vec<u8> {
    Writer::new(42, 10).i32(stack).done()
}

/// The server opens the bank's window, after a click on a banker or the use of a Storage Vault.
pub const BANK_OPENS: Op = Op::Kind(42, 18);

/// Move a bag entry into the bank, or back with a negative count.
pub fn bank(me: u64, stack: i32, count: i32) -> Vec<u8> {
    Writer::new(42, 17).u64(me).i32(stack).i32(count).done()
}

/// A job that a trainer teaches (147/1, `job_browser::encode`). The numbers are ids for
/// [`crate::text`] and one image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Teachable {
    pub job: i32,
    pub icon: i32,
    pub title: i32,
    pub description: i32,
}

pub const TEACHABLE: Op = Op::Byte(147, 1);

pub fn teachable(message: &[u8]) -> Option<Vec<Teachable>> {
    if !TEACHABLE.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(3)?;
    let count = r.u32().filter(|count| *count as usize <= MAX_JOBS)?;
    let row = |r: &mut Reader| {
        r.skip(4)?;
        let job = r.i32()?;
        r.skip(4)?;
        let icon = r.i32()?;
        r.skip(4)?;
        Some(Teachable { job, icon, title: r.i32()?, description: r.i32()? })
    };
    (0..count).map(|_| row(&mut r)).collect()
}

/// Change to another job of [`Items::jobs`].
pub fn change_job(job: i32) -> Vec<u8> {
    Writer::new(26, 13).i32(job).done()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: i32, slot: i32, class: i32) -> Vec<u8> {
        let w = Writer::default();
        let w = [id, 5, 6, 70, 0, 0, 0, 90, class, 0, slot].into_iter().fold(w, Writer::i32);
        let w = w.u8(0).u8(0).text("hat.adr").text("");
        let w = [2, 1, 4].into_iter().fold(w, Writer::i32).u8(0).u8(0);
        let w = [0, 0, 12, 3, 2, 0, 0].into_iter().fold(w, Writer::i32).u8(0).i32(1).u8(0).text("").u8(0);
        let w = [10, 0, 0, 0, 45, 0, 0, 0, 1].into_iter().fold(w, Writer::i32).bytes(&[0; 17]);
        w.i32(1).bytes(&[0; 16]).done()
    }

    fn job_record(id: i32, worn: &[(i32, i32)]) -> Vec<u8> {
        let w = [id, 7, 8, 0, 9, 0, 11, 0].into_iter().fold(Writer::default(), Writer::i32).u8(0).i32(0);
        let w = w.i32(1).i32(1).i32(33).i32(0).bytes(&[0; 10]);
        let w = [0, 4, 50, 0, 0, 0, worn.len() as i32].into_iter().fold(w, Writer::i32);
        worn.iter().fold(w, |w, (slot, id)| w.i32(*slot).i32(*id).i32(*slot)).i32(0).i32(0).i32(0).done()
    }

    fn sized(family: u16, kind: u16, body: &[u8]) -> Vec<u8> {
        Writer::new(family, kind).u32(body.len() as u32).bytes(body).done()
    }

    #[test]
    fn the_table_follows_the_server_and_survives_any_bytes() {
        let add = |id: i32| {
            let new = Writer::default().i32(500).i32(0).i32(id).i32(3).i32(0).i32(0).u8(0).i32(1).u8(0);
            sized(38, 2, &new.bytes(&record(500, 1, 33)).done())
        };
        let equip = Writer::new(38, 5).i32(41).text("hat.adr").text("").text("").i32(0).i32(0).i32(1);
        let messages = [
            sized(38, 21, &job_record(2, &[(3, 40), (7, 0), (1, 0)])),
            add(41),
            equip.i32(2).i32(33).u8(1).done(),
            Writer::new(38, 3).i32(41).i32(2).i32(-1).i32(0).i32(1).u64(0).done(),
            Writer::new(38, 14).i32(2).i32(5).i32(20).i32(0).i32(0).i32(0).done(),
            Writer::new(38, 31).i32(1).i32(20).done(),
            Writer::new(38, 19).i32(750).done(),
        ];
        let mut items = Items::default();
        for message in &messages {
            assert!(items.read(message), "{:?}", &message[..4]);
        }
        let hat = items.worn(slot::HEAD).unwrap();
        assert_eq!((hat.id, hat.count, hat.at_hand(), items.owned(500)), (41, 2, 1, 1));
        let what = items.what(41).unwrap();
        assert_eq!((what.icon, what.price_for(false), what.price_for(true), what.worth), (70, 90, 81, 45));
        assert_eq!((what.min_rank, what.rarity, what.sells()), (3, 2, true));
        let job = &items.jobs[&items.job];
        assert_eq!((job.id, job.rank, job.percent, job.badge, job.classes.clone()), (2, 5, 20, 11, vec![33]));
        assert_eq!((items.coins, items.bank, items.cannot_wear(500)), (750, Some((1, 20)), None));
        items.gender = 1;
        assert!(items.cannot_wear(500).is_some_and(|why| why.contains("girls")));

        // The Oversized Ears: no model for a pixie boy (2), known by the model, or by the number before that.
        (items.gender, items.body) = (0, 2);
        let giant = "Freestyle_<race>_<gender>_Head_GiantEars.adr";
        items.definitions.get_mut(&500).unwrap().model = giant.into();
        assert!(items.lacks_model(500) && items.lacks_model(22928) && !items.lacks_model(501));
        assert!(items.cannot_wear(500).is_some_and(|why| why.contains("does not fit")));
        items.body = 1;
        assert!(!items.lacks_model(500) && !items.lacks_model(22928) && items.cannot_wear(500).is_none());
        assert!(items.read(&Writer::new(38, 4).i32(41).done()) && !items.is_worn(41));

        // Cut anywhere, a message changes nothing; with any four bytes at their worst, no panic.
        for message in &messages {
            for end in 0..message.len() - 4 {
                let mut items = Items::default();
                assert!(!items.read(&message[..end]) || message[2] == 21, "{:?} {end}", &message[..4]);
            }
            for at in 4..message.len().saturating_sub(4) {
                let mut bad = message.clone();
                bad[at..at + 4].fill(0xff);
                Items::default().read(&bad);
                items.read(&bad);
            }
        }
        assert!(!items.read(&[12, 0, 255, 255, 255, 255, 1]) && !items.read(&[]));
    }
}
