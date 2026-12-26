//! Buying, wearing, selling, storing and changing job against the real server, and all of it still
//! there after a restart. Needs `FREEREALMS_NET_FIXTURE` as `solo.rs` does, and skips without it.
use freerealms_net::{
    wire::{
        items::{self, Items},
        Op, market, shop, talk,
    },
    *,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Wake, who sells post uniforms in Sanctuary, and Bezzle the banker.
const WAKE: &str = "Wake";
const BEZZLE: &str = "Bezzle";
const SHIRT: i32 = 75957;
const SHOES: i32 = SHIRT + 1;
/// A colour of the palette that the shirt comes in.
const COLOR: i32 = 233;
/// Who teaches the Postman job, and its row in their menu.
const TRAINER: &str = "Felipe";
const LEARN: i32 = 412445;
/// The menu row of a shop.
const SHOP: i32 = 30139;

struct Player {
    client: Client,
    items: Items,
    people: Vec<Actor>,
    heard: Vec<Vec<u8>>,
}

impl Player {
    fn enter(solo: &Solo, who: Character) -> Self {
        let client = Client::connect(solo.realm(), who).unwrap();
        let mut player = Self { client, items: Items::default(), people: Vec::new(), heard: Vec::new() };
        player.until("the player's own record", |player| player.items.job != 0);
        player
    }

    /// Listen until it is so.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(12);
        while !done(self) {
            assert!(Instant::now() < end, "waited for {what}");
            match self.client.next_event(Duration::from_millis(50)) {
                Some(Event::Packet(message)) => {
                    let mine = Items::WANTS.iter().any(|op| op.matches(&message));
                    // A new job's clothes come before the job, and once more in its record.
                    let early = Op::Kind(38, 5).matches(&message);
                    assert!(self.items.read(&message) == mine || early, "{:?}", &message[..message.len().min(80)]);
                    self.heard.push(message);
                }
                Some(Event::Added(actor)) => self.people.push(*actor),
                Some(Event::System(line)) => println!("said: {line}"),
                Some(Event::Expired | Event::Disconnected(_)) => panic!("lost the world"),
                _ => {}
            }
        }
    }

    /// Go to somebody and click.
    fn visit(&mut self, name: &str) -> u64 {
        self.client.chat(&format!("realm goto {name}"));
        self.until(name, |player| player.people.iter().any(|actor| actor.name.contains(name)));
        let guid = self.people.iter().rfind(|actor| actor.name.contains(name)).unwrap().guid;
        self.until("a moment", {
            let end = Instant::now() + Duration::from_secs(2);
            move |_| Instant::now() > end
        });
        self.heard.clear();
        self.client.interact(guid);
        guid
    }

    /// Click somebody and pick a row of their menu.
    fn pick(&mut self, name: &str, text: i32) {
        self.visit(name);
        self.until("a menu", |me| me.heard(talk::menu).is_some());
        let menu = self.heard(talk::menu).unwrap();
        let row = menu.choices.iter().find(|row| row.text == text).unwrap_or_else(|| panic!("{menu:?}"));
        self.client.send(&talk::select(menu.guid, row.id));
    }

    fn heard<T>(&self, read: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        self.heard.iter().rev().find_map(|message| read(message))
    }
}

#[test]
fn a_player_shops_and_finds_everything_again() {
    let Some(fixture) = std::env::var_os("FREEREALMS_NET_FIXTURE").map(PathBuf::from) else {
        eprintln!("skipped: FREEREALMS_NET_FIXTURE is not set");
        return;
    };
    let root = std::env::temp_dir().join(format!("freerealms-items-{}", std::process::id()));
    let config = SoloConfig {
        content: fixture.join("content"),
        terrain: Some(fixture.join("terrain")),
        client: fixture.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    };
    load_names(&config.client).unwrap();
    staff_for_tests();
    let solo = Solo::start(&config).unwrap();
    let new = new_character(&config.client, StartingLook::HumanFemale, "Willow", "Tester").unwrap();
    let mut me = Player::enter(&solo, Character::New(new));
    println!("{} coins, member {}, gender {}", me.items.coins, me.items.member, me.items.gender);
    for job in me.items.jobs.values() {
        println!("job {} {:?} rank {} wears {:?}", job.id, text(job.name), job.rank, job.worn);
    }
    for stack in me.items.stacks.values() {
        println!("{stack:?} {}", me.items.name(stack.item));
    }
    assert!(me.items.stacks.values().all(|stack| me.items.definitions.contains_key(&stack.item)));

    // Learn the Postman job, or the shop sells nothing; then buy a post shirt and wear it.
    let jobs: Vec<i32> = me.items.jobs.keys().copied().collect();
    let known = jobs.len();
    if me.items.coins < 2000 {
        me.client.chat("realm coins 2000");
        me.until("coins", |me| me.items.coins >= 2000);
    }
    me.pick(TRAINER, LEARN);
    me.until("a new job", |me| me.items.jobs.len() == known + 1);
    let post = *me.items.jobs.keys().find(|id| !jobs.contains(id)).unwrap();
    me.client.send(&items::change_job(post));
    me.until("the new job", |me| me.items.job == post);
    me.pick(WAKE, SHOP);
    me.until("the stock", |me| me.heard(shop::stock).is_some());
    let (merchant, offers) = me.heard(shop::stock).unwrap();
    assert!(offers.iter().any(|offer| offer.item == SHIRT && offer.can_buy && offer.palette == 1), "{offers:?}");
    let price = me.items.definitions[&SHIRT].price_for(me.items.member);
    let coins = me.items.coins;
    me.client.send(&shop::buy(merchant, SHIRT, COLOR, 1));
    me.until("the receipt", |me| me.heard(shop::receipt).is_some());
    let receipt = me.heard(shop::receipt).unwrap();
    assert_eq!((receipt.refusal(), receipt.sold, receipt.price), (None, false, price), "{receipt:?}");
    me.until("the shirt and the coins", |me| me.items.owned(SHIRT) == 1 && me.items.coins == coins - price);
    let shirt = *me.items.stacks.values().find(|stack| stack.item == SHIRT).unwrap();
    assert_eq!((shirt.tint, me.items.cannot_wear(SHIRT)), (COLOR, None));
    let slot = me.items.definitions[&SHIRT].slot;
    let old = me.items.worn(slot).copied();
    let job = me.items.job;
    me.client.send(&items::wear(shirt.id, job, slot));
    me.until("the shirt worn", |me| me.items.is_worn(shirt.id));

    // Sell a second one, buy it back and sell it again.
    me.heard.clear();
    me.client.send(&shop::buy(merchant, SHOES, 0, 1));
    me.until("the shoes", |me| me.items.owned(SHOES) == 1 && me.heard(shop::receipt).is_some());
    let shoes = me.items.stacks.values().find(|stack| stack.item == SHOES).unwrap().id;
    let worth = me.items.definitions[&SHOES].worth;
    let coins = me.items.coins;
    me.heard.clear();
    me.client.send(&shop::sell(merchant, shoes, 1));
    me.until("the sale", |me| me.heard(shop::receipt).is_some() && me.items.coins == coins + worth);
    let sale = me.heard(shop::receipt).unwrap();
    assert_eq!((sale.refusal(), sale.sold, me.items.owned(SHOES)), (None, true, 0), "{sale:?}");
    me.client.send(&shop::buy_back(sale.transaction));
    me.until("the shoes back", |me| me.items.owned(SHOES) == 1 && me.heard(shop::bought_back).is_some());
    assert_eq!((me.heard(shop::bought_back), me.items.coins), (Some((sale.transaction, None)), coins));

    // Store the shoes.
    me.visit(BEZZLE);
    me.until("the bank", |me| me.heard(|m| items::BANK_OPENS.matches(m).then_some(())).is_some());
    println!("bank {:?}", me.items.bank);
    let shoes = me.items.stacks.values().find(|stack| stack.item == SHOES).unwrap().id;
    me.client.send(&items::bank(me.client.guid(), shoes, 1));
    me.until("the shoes stored", |me| me.items.stacks[&shoes].banked == 1);
    assert_eq!(me.items.owned(SHOES), 0);

    // Spend some of the Station Cash that the server gives a new player.
    me.heard.clear();
    me.client.send(&market::ask());
    me.client.send(&market::ask_owned());
    me.until("the Station Cash shop", |me| me.heard(market::store).is_some() && me.heard(market::owned).is_some());
    let (goods, balance) = (me.heard(market::store).unwrap(), me.heard(market::balance).unwrap());
    let (shelves, groups) = (me.heard(market::shelves).unwrap(), me.heard(market::groups).unwrap());
    println!("{balance} Station Cash, {} bundles on {} shelves", goods.len(), shelves.len());
    assert!(goods.iter().all(|one| groups.get(&one.group).is_some_and(|id| shelves.iter().any(|shelf| shelf.id == *id))));
    let single = |one: &&market::Bundle| one.items.len() == 1 && one.price <= balance;
    let bundle = goods.iter().filter(single).min_by_key(|one| one.price).expect("something to afford").clone();
    let (item, had) = (bundle.items[0].0, me.items.owned(bundle.items[0].0));
    me.client.send(&market::order(&bundle, 7));
    me.until("the order", |me| me.heard(market::ordered).is_some());
    let answer = me.heard(market::ordered).unwrap();
    assert_eq!(answer, market::Ordered { order: 7, paid: bundle.price, refusal: None });
    assert_eq!(me.heard(market::balance), Some(balance - bundle.price));
    assert_eq!(me.items.owned(item), had + bundle.items[0].1);

    // Another job, in its own clothes.
    let other = *me.items.jobs.keys().find(|id| **id != job).expect("a second job");
    me.client.send(&items::change_job(other));
    me.until("the other job", |me| me.items.job == other);
    assert!(!me.items.is_worn(shirt.id));

    let before = me.items.clone();
    me.client.leave();
    solo.stop().unwrap();
    let solo = Solo::start(&config).unwrap();
    let me = Player::enter(&solo, Character::First);
    assert_eq!((me.items.coins, me.items.job), (before.coins, other));
    assert_eq!(me.items.stacks, before.stacks);
    assert_eq!(me.items.jobs, before.jobs);
    assert_ne!(me.items.jobs[&job].worn.get(&slot), old.map(|old| old.id).as_ref());
    drop(me);
    drop(solo);
    std::fs::remove_dir_all(&root).unwrap();
}
