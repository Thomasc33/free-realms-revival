//! The Cheats page: shortcuts for the person hosting. Each click runs one `realm` command as the
//! admin's own character, at once, and shows the game's answer. The staff panel owns the session,
//! so these calls keep its local-realm-only rule; clicks wait in a short queue and never repeat.
use super::*;
use std::collections::{HashMap, VecDeque};

const MAX_TEXT: usize = 200;
const MAX_QUEUE: usize = 8;
const MAX_COINS: u32 = 1_000_000;
/// The server sends pictures of at most 64 KiB.
const MAX_PICTURE: usize = 64 * 1024;
const MAX_PICTURES: usize = 400;
const RECHECK: Duration = Duration::from_secs(3);

/// What the kind menu shows, and the item table's filter for it.
const KINDS: &[(&str, &str)] = &[
    ("Everything", ""),
    ("Pets", "type=2"),
    ("Pet clothes", "type=3"),
    ("Mounts", "type=19"),
    ("Karts", "type=11"),
    ("House lots", "type=16"),
    ("Furniture", "category=53"),
    ("Decorations", "category=54"),
    ("Wall hangings", "category=52"),
    ("Outdoor", "category=57"),
    ("Exterior", "category=56"),
    ("Building blocks", "category=147"),
    ("More building blocks", "category=4"),
    ("Hats", "category=101"),
    ("Shirts and dresses", "category=103"),
    ("Pants", "category=104"),
    ("Shoes", "category=105"),
    ("Gloves", "category=102"),
    ("Jewelry", "category=108"),
    ("Shoulders and backs", "category=106"),
    ("Costumes", "category=201"),
    ("Hair, eyes and face", "type=12"),
    ("Weapons", "category=207"),
    ("Tools", "category=107"),
    ("Food", "category=10"),
    ("Potions", "category=9"),
    ("Recipes", "type=5"),
    ("Trading cards", "type=7"),
    ("Titles", "type=13"),
];

/// The server names a battle after the enemy that starts it; these are the names players know.
fn battle_name(id: u32) -> Option<&'static str> {
    Some(match id {
        96 => "Troll Summoner Madness",
        12301 => "Bixies Gone Wild",
        12302 => "Band of Robgoblins",
        12303 => "Stone Heart's Hideaway",
        12310 => "Petty Yetis",
        12311 => "Pixie Hunters",
        12340 => "The Bandit Thugamug",
        12350 => "Sheep Watch",
        12360 => "Bandit Hideout",
        12370 => "Bixie Hive",
        12400 => "King of the Ring",
        _ => return None,
    })
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Section {
    #[default]
    Quick,
    Items,
    Travel,
    Events,
    Typed,
}

const SECTIONS: [(Section, &str); 5] = [
    (Section::Quick, "Quick"),
    (Section::Items, "Items"),
    (Section::Travel, "Travel"),
    (Section::Events, "Events and battles"),
    (Section::Typed, "Type your own"),
];

#[derive(Deserialize)]
struct Place {
    name: String,
    at: [f32; 3],
}

#[derive(Deserialize)]
struct Battle {
    id: u32,
    name: String,
}

#[derive(Default, Deserialize)]
pub(super) struct Choices {
    places: Vec<Place>,
    battles: Vec<Battle>,
    events: Vec<Spawn>,
}

#[derive(Deserialize)]
struct WireItem {
    item_id: i32,
    name: String,
    png: Option<String>,
}

pub(super) struct Found {
    item_id: i32,
    name: String,
    picture: Option<egui::ColorImage>,
}

/// One call for the panel's worker.
pub(super) enum Ask {
    Run(String),
    /// Refresh the saved spots without touching the shown result.
    Marks,
    Choices,
    InWorld(u64),
    Items(String),
}

pub(super) enum Told {
    Ran(Vec<String>),
    Marks(Vec<String>),
    Choices(Choices),
    InWorld(bool),
    Items(Rows<Found>),
}

impl Ask {
    pub(super) fn send(self, session: &Session) -> Result<Told, String> {
        let run = |text: &str| -> Result<Vec<String>, String> {
            answer(&session.post("/command", &json!({ "text": tidy(text)? }))?)
        };
        Ok(match self {
            Self::Run(text) => Told::Ran(run(&text)?),
            Self::Marks => Told::Marks(spots(&run("marks")?)),
            Self::Choices => {
                let reply = session.get("/command").map_err(|e| {
                    if e.starts_with("Admin 404") {
                        "This realm's server is too old for cheats. Update the server and start hosting again.".into()
                    } else {
                        e
                    }
                })?;
                Told::Choices(choices(reply)?)
            }
            Self::InWorld(account) => {
                let list: Rows<Player> = decode(session.get(&format!("/players?page=1&q={account}"))?)?;
                Told::InWorld(list.rows.iter().any(|p| p.account == account && p.online))
            }
            Self::Items(path) => {
                let page: Rows<WireItem> = decode(session.get(&path)?)?;
                Told::Items(Rows {
                    rows: page.rows.into_iter().map(|item| Found {
                        name: clean_name(&item.name, item.item_id),
                        picture: item.png.as_deref().and_then(picture),
                        item_id: item.item_id,
                    }).collect(),
                    total: page.total,
                    page_size: page.page_size,
                })
            }
        })
    }
}

/// One command as the server takes it: no leading `realm`, one line, at most 200 bytes.
fn tidy(text: &str) -> Result<String, String> {
    if text.chars().any(char::is_control) {
        return Err("Type one line, without special characters.".into());
    }
    let mut text = text.trim();
    if let Some((word, rest)) = text.split_once(' ')
        && word.eq_ignore_ascii_case("realm")
    {
        text = rest.trim_start();
    }
    if text.is_empty() {
        return Err("Type something first.".into());
    }
    if text.len() > MAX_TEXT {
        return Err("That is too long. Keep it under 200 characters.".into());
    }
    Ok(text.to_owned())
}

fn answer(reply: &Value) -> Result<Vec<String>, String> {
    let lines = reply["lines"].as_array().filter(|_| reply["ok"] == true)
        .ok_or("The realm did not confirm this cheat. Look in the game before trying again.")?;
    let shown: Vec<String> = lines.iter().take(20).filter_map(Value::as_str)
        .map(|line| line.chars().filter(|c| !c.is_control()).take(1000).collect::<String>())
        .filter(|line| !line.trim().is_empty())
        .collect();
    Ok(if shown.is_empty() { vec!["Done. Look in the game.".into()] } else { shown })
}

/// The names in `Marks: home (zone 0, -12, 34); shop (zone 0, 1, 2).`
fn spots(lines: &[String]) -> Vec<String> {
    lines.iter().filter_map(|line| line.strip_prefix("Marks: "))
        .flat_map(|list| list.split("; "))
        .filter_map(|spot| Some(spot.rsplit_once(" (zone ")?.0.to_owned()))
        .collect()
}

fn choices(value: Value) -> Result<Choices, String> {
    let mut all: Choices = decode(value)?;
    all.places.retain(|p| p.at.iter().all(|v| v.is_finite()));
    all.places.sort_by(|a, b| a.name.cmp(&b.name));
    for group in all.places.chunk_by_mut(|a, b| a.name == b.name) {
        if group.len() > 1 {
            for (i, place) in group.iter_mut().enumerate() {
                let _ = write!(place.name, " ({})", i + 1);
            }
        }
    }
    for battle in &mut all.battles {
        if let Some(name) = battle_name(battle.id) {
            battle.name = name.into();
        }
    }
    all.battles.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

/// The game's names carry grammar notes, as in `{n}Hightops{pl="Hightops"}`.
fn clean_name(raw: &str, id: i32) -> String {
    let mut depth = 0_u32;
    let mut name = String::new();
    for c in raw.chars().filter(|c| !c.is_control()) {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => name.push(c),
            _ => {}
        }
    }
    let name = name.trim();
    if name.is_empty() { format!("Item {id}") } else { name.to_owned() }
}

fn picture(hex: &str) -> Option<egui::ColorImage> {
    if hex.len() > 2 * MAX_PICTURE || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let png: Vec<u8> = (0..hex.len()).step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<_>>()?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

pub(super) struct Cheats {
    /// The request in flight is one of ours.
    pub(super) busy: bool,
    queue: VecDeque<Ask>,
    section: Section,
    result: Vec<String>,
    failed: bool,
    asked: bool,
    choices: Option<Choices>,
    in_world: Option<bool>,
    checked: Option<Instant>,
    coins: u32,
    cash: u32,
    level: u32,
    find: Search,
    kind: usize,
    count: u32,
    found: Option<Rows<Found>>,
    pictures: HashMap<i32, egui::TextureHandle>,
    place: String,
    person: String,
    spot: String,
    marks: Option<Vec<String>>,
    typed: String,
}

impl Default for Cheats {
    fn default() -> Self {
        Self {
            busy: false,
            queue: VecDeque::new(),
            section: Section::Quick,
            result: Vec::new(),
            failed: false,
            asked: false,
            choices: None,
            in_world: None,
            checked: None,
            coins: 5000,
            cash: 5000,
            level: 20,
            find: Search::default(),
            kind: 0,
            count: 1,
            found: None,
            pictures: HashMap::new(),
            place: String::new(),
            person: String::new(),
            spot: String::new(),
            marks: None,
            typed: String::new(),
        }
    }
}

impl Cheats {
    /// Look again at the lists and at whether the character is in the world.
    pub(super) fn refresh(&mut self) {
        self.asked = false;
        self.in_world = None;
        self.checked = None;
        self.marks = None;
        self.found = None;
    }

    pub(super) fn next(&mut self) -> Option<Ask> {
        self.queue.pop_front()
    }

    pub(super) fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn tell(&mut self, told: Told) {
        match told {
            Told::Ran(lines) => {
                self.result = lines;
                self.failed = false;
                self.in_world = Some(true);
            }
            Told::Marks(marks) => self.marks = Some(marks),
            Told::Choices(choices) => self.choices = Some(choices),
            Told::InWorld(yes) => self.in_world = Some(yes),
            Told::Items(rows) => {
                if self.pictures.len() > MAX_PICTURES {
                    self.pictures.clear();
                }
                self.found = Some(rows);
            }
        }
    }

    /// A refused or lost call also drops the clicks that waited behind it.
    pub(super) fn fail(&mut self, message: &str) {
        self.queue.clear();
        self.failed = true;
        if message.contains("Enter the world") {
            // The page says this itself for as long as it is true.
            self.in_world = Some(false);
            self.result.clear();
            return;
        }
        let plain = message.strip_prefix("Admin ").and_then(|m| m.split_once(": "))
            .map_or(message, |(_, reason)| reason);
        self.result = vec![plain.to_owned()];
    }

    fn ask(&mut self, ask: Ask) {
        if self.queue.len() < MAX_QUEUE {
            self.queue.push_back(ask);
        }
    }

    fn run(&mut self, text: &str) -> bool {
        match tidy(text) {
            Ok(text) => {
                self.ask(Ask::Run(text));
                true
            }
            Err(message) => {
                self.result = vec![message];
                self.failed = true;
                false
            }
        }
    }

    fn search(&mut self) {
        let mut path = self.find.path("items", "q");
        path.push_str("&browse=1");
        let filter = KINDS[self.kind].1;
        if !filter.is_empty() {
            path.push('&');
            path.push_str(filter);
        }
        self.found = None;
        self.ask(Ask::Items(path));
    }

    pub(super) fn show(&mut self, ui: &mut Ui, me: &Value, working: bool) {
        if !self.asked {
            self.asked = true;
            self.ask(Ask::Choices);
            if self.section == Section::Items {
                self.search();
            }
        }
        // Until the character is in the world, look again now and then, so the buttons wake up.
        if self.in_world != Some(true) && !self.busy {
            if self.checked.is_none_or(|at| at.elapsed() >= RECHECK) {
                self.checked = Some(Instant::now());
                if let Some(account) = me["account"].as_u64() {
                    self.ask(Ask::InWorld(account));
                }
            }
            ui.ctx().request_repaint_after(RECHECK);
        }
        let before = self.section;
        ui.horizontal_wrapped(|ui| {
            for (section, label) in SECTIONS {
                let chosen = self.section == section;
                if ui.add(egui::Button::new(label).selected(chosen)).clicked() {
                    self.section = section;
                }
            }
        });
        if self.section != before && self.section == Section::Items && self.found.is_none() {
            self.search();
        }
        let ready = self.in_world == Some(true);
        if ready && self.section == Section::Travel && self.marks.is_none() {
            self.marks = Some(Vec::new());
            self.ask(Ask::Marks);
        }
        self.result_ui(ui, working && self.busy);
        ui.add_space(2.0);
        match self.section {
            Section::Quick => self.quick_ui(ui, ready),
            Section::Items => self.items_ui(ui, ready),
            Section::Travel => self.travel_ui(ui, ready),
            Section::Events => self.events_ui(ui, ready),
            Section::Typed => self.typed_ui(ui, ready),
        }
    }

    /// One band, always in the same place: what the game answered, or why nothing works yet.
    fn result_ui(&self, ui: &mut Ui, working: bool) {
        let bad = self.failed && !self.result.is_empty();
        let border = if bad { CORAL } else { Color32::from_rgb(67, 123, 126) };
        egui::Frame::new().fill(SEA).corner_radius(8).stroke(egui::Stroke::new(1.0_f32, border))
            .inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let away = self.in_world == Some(false);
                if away {
                    ui.colored_label(GOLD, "Your character is not in the world yet. Enter the world in the game first.");
                }
                egui::ScrollArea::vertical().id_salt("cheat-result").max_height(66.0).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for line in &self.result {
                        ui.colored_label(if self.failed { CORAL } else { MINT }, line);
                    }
                    if self.result.is_empty() && !away {
                        ui.colored_label(SOFT, if working {
                            "One moment..."
                        } else {
                            "Cheats work on your own character, right away. The game's answer shows here."
                        });
                    }
                });
            });
    }

    fn quick_ui(&mut self, ui: &mut Ui, ready: bool) {
        let mut run = None;
        scroll(ui, "cheat-quick", |ui| {
            for (title, word, amount) in [("Coins", "coins", &mut self.coins), ("Station Cash", "sc", &mut self.cash)] {
                card(ui, |ui| {
                    heading(ui, title, 18.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::DragValue::new(amount).range(1..=MAX_COINS).speed(50.0))
                            .on_hover_text("Click to type a number, or drag.");
                        if primary(ui, "Give", ready) { run = Some(format!("{word} {amount}")); }
                        ui.add_space(8.0);
                        for (label, n) in [("+1,000", 1000), ("+10,000", 10_000), ("+100,000", 100_000), ("+1,000,000", MAX_COINS)] {
                            if go(ui, label, ready) { run = Some(format!("{word} {n}")); }
                        }
                    });
                });
            }
            card(ui, |ui| {
                heading(ui, "Level of your current job", 18.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Slider::new(&mut self.level, 1..=20));
                    if primary(ui, "Set level", ready) { run = Some(format!("level {}", self.level)); }
                });
            });
            card(ui, |ui| {
                heading(ui, "Right now", 18.0);
                ui.horizontal_wrapped(|ui| {
                    for (label, command, hint) in [
                        ("Heal me", "heal", "Fills your health and energy during a fight."),
                        ("God mode on / off", "god", "Enemies cannot hurt you. Click again to turn it off."),
                        ("Win this fight", "win", "Ends the fight you are in as a win."),
                        ("Leave this activity", "exit", "Takes you out of a game, race or battle."),
                    ] {
                        if ui.add_enabled(ready, egui::Button::new(label).min_size(egui::vec2(120.0, 32.0)))
                            .on_hover_text(hint).clicked()
                        {
                            run = Some(command.into());
                        }
                    }
                });
            });
        });
        if let Some(text) = run { self.run(&text); }
    }

    fn items_ui(&mut self, ui: &mut Ui, ready: bool) {
        let mut search = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Kind");
            egui::ComboBox::from_id_salt("cheat-kind").width(190.0).height(320.0)
                .selected_text(KINDS[self.kind].0)
                .show_ui(ui, |ui| {
                    for (i, (label, _)) in KINDS.iter().enumerate() {
                        if ui.selectable_value(&mut self.kind, i, *label).changed() { search = true; }
                    }
                });
            ui.add_space(8.0);
            ui.label("How many");
            ui.add(egui::DragValue::new(&mut self.count).range(1..=999))
                .on_hover_text("Click to type a number, or drag.");
            if let Some(found) = &self.found {
                ui.colored_label(SOFT, format!("{} found", found.total));
            }
        });
        if search { self.find.offset = 0; }
        let more = self.find.has_more(self.found.as_ref());
        if self.find.bar(ui, "Part of a name, or an item number", more) { search = true; }
        if search { self.search(); }
        let Some(found) = &mut self.found else { return };
        if found.rows.is_empty() {
            ui.colored_label(SOFT, "Nothing matches. Try a shorter name or another kind.");
            return;
        }
        for item in &mut found.rows {
            if let Some(image) = item.picture.take()
                && !self.pictures.contains_key(&item.item_id)
            {
                let name = format!("cheat-item-{}", item.item_id);
                self.pictures.insert(item.item_id, ui.ctx().load_texture(name, image, Default::default()));
            }
        }
        let mut give = None;
        let page = (self.find.offset, self.kind);
        egui::ScrollArea::vertical().id_salt(("cheat-items", page)).auto_shrink([false, false]).show(ui, |ui| {
            // Two columns when there is room.
            let columns = if ui.available_width() >= 640.0 { 2 } else { 1 };
            for pair in found.rows.chunks(columns) {
                ui.columns(columns, |cells| for (cell, item) in cells.iter_mut().zip(pair) {
                    cell.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
                        if let Some(texture) = self.pictures.get(&item.item_id) {
                            egui::Image::new(texture).paint_at(ui, rect);
                        } else {
                            ui.painter().rect_filled(rect.shrink(3.0), 6.0, Color32::from_rgb(20, 83, 91));
                        }
                        if go(ui, "Give", ready) { give = Some(item.item_id); }
                        ui.add(egui::Label::new(&item.name).truncate())
                            .on_hover_text(format!("Item number {}", item.item_id));
                    });
                });
            }
        });
        if let Some(id) = give {
            self.run(&format!("give {id} {}", self.count));
        }
    }

    fn travel_ui(&mut self, ui: &mut Ui, ready: bool) {
        let mut run = None;
        let mut saved = false;
        ui.columns(2, |columns| {
            let left = &mut columns[0];
            heading(left, "Places", 18.0);
            left.add(egui::TextEdit::singleline(&mut self.place).hint_text(RichText::new("Find a place").color(SOFT))
                .char_limit(64).desired_width(f32::INFINITY));
            let wanted = self.place.trim().to_lowercase();
            let places = self.choices.iter().flat_map(|c| &c.places)
                .filter(|p| p.name.to_lowercase().contains(&wanted)).collect::<Vec<_>>();
            if places.is_empty() && self.choices.is_some() {
                left.colored_label(SOFT, "No place has that name.");
            }
            scroll(left, "cheat-places", |ui| {
                for place in places {
                    ui.horizontal(|ui| {
                        let [x, y, z] = place.at;
                        if go(ui, "Go", ready) { run = Some(format!("goto {x} {y} {z}")); }
                        ui.add(egui::Label::new(&place.name).truncate());
                    });
                }
            });
            scroll(&mut columns[1], "cheat-spots", |ui| {
                card(ui, |ui| {
                    heading(ui, "Go to a person", 18.0);
                    if line_and_button(ui, &mut self.person, "Their name", "Go", ready) {
                        run = Some(format!("goto {}", self.person.trim()));
                    }
                    ui.colored_label(SOFT, "A player who is online, or someone near you.");
                });
                card(ui, |ui| {
                    heading(ui, "Saved spots", 18.0);
                    if line_and_button(ui, &mut self.spot, "Name this spot", "Save", ready) {
                        run = Some(format!("mark {}", self.spot.trim()));
                        saved = true;
                    }
                    let marks = self.marks.as_deref().unwrap_or_default();
                    if marks.is_empty() {
                        ui.colored_label(SOFT, "Saves where you stand, so you can come back.");
                    }
                    for name in marks {
                        ui.horizontal(|ui| {
                            if go(ui, "Return", ready) { run = Some(format!("goto mark {name}")); }
                            ui.add(egui::Label::new(name).truncate());
                        });
                    }
                });
                card(ui, |ui| {
                    if go(ui, "Where am I?", ready) { run = Some("here".into()); }
                    ui.colored_label(SOFT, "Travel works in the open world. Leave a house, game or battle first.");
                });
            });
        });
        if let Some(text) = run && self.run(&text) && saved {
            self.spot.clear();
            self.ask(Ask::Marks);
        }
    }

    fn events_ui(&mut self, ui: &mut Ui, ready: bool) {
        let mut run = None;
        ui.columns(2, |columns| {
            let choices = self.choices.as_ref();
            scroll(&mut columns[0], "cheat-events", |ui| {
                heading(ui, "Seasonal events", 18.0);
                ui.colored_label(SOFT, "For everyone on this realm. By date follows the real calendar.");
                for event in choices.iter().flat_map(|c| &c.events) {
                    card(ui, |ui| {
                        ui.add(egui::Label::new(&event.name).truncate());
                        ui.horizontal(|ui| {
                            for (label, mode) in [("On", "on"), ("Off", "off"), ("By date", "calendar")] {
                                if go(ui, label, ready) { run = Some(format!("event season {} {mode}", event.key)); }
                            }
                        });
                    });
                }
            });
            scroll(&mut columns[1], "cheat-battles", |ui| {
                heading(ui, "Battles", 18.0);
                for battle in choices.iter().flat_map(|c| &c.battles) {
                    ui.horizontal(|ui| {
                        if go(ui, "Start", ready) { run = Some(format!("battle {}", battle.id)); }
                        ui.add(egui::Label::new(&battle.name).truncate());
                    });
                }
                ui.add_space(6.0);
                heading(ui, "More to do", 18.0);
                ui.horizontal_wrapped(|ui| {
                    if go(ui, "Pirate ships", ready) { run = Some("pirates 1".into()); }
                    if go(ui, "Kart garage", ready) { run = Some("garage".into()); }
                });
            });
        });
        if let Some(text) = run { self.run(&text); }
    }

    fn typed_ui(&mut self, ui: &mut Ui, ready: bool) {
        scroll(ui, "cheat-typed", |ui| {
            heading(ui, "Type your own", 18.0);
            ui.label("Any realm command. You can leave out the word realm.");
            let mut text = std::mem::take(&mut self.typed);
            if line_and_button(ui, &mut text, "For example: coins 1000", "Run", ready) && self.run(&text) {
                text.clear();
            }
            self.typed = text;
            ui.add_space(4.0);
            for (command, about) in [
                ("bring <name>", "Bring a player to you"),
                ("broadcast <words>", "Show a message to everyone"),
                ("invisible", "Hide from other players. Type visible to come back"),
                ("event season", "List the seasonal events and whether they are on"),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(GOLD, command);
                    ui.colored_label(SOFT, about);
                });
            }
        });
    }

    /// Made-up rows for `--test-cheats SECTION --screenshot`; it contacts no realm.
    pub(super) fn preview(section: &str) -> Self {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let places = ["Sanctuary", "Snowhill", "Briarwood", "Lakeshore", "Seaside", "Cooking Table",
            "Cooking Table", "Greenwood Forest", "Cobblestone Village", "Merry Vale", "Highroad Junction",
            "Stillwater Crossing", "Perry's Pasture", "Wildwood Speedway", "Blackspore"];
        let events = [("halloween", "Super Spooktacular"), ("snow_days", "Snow Days"), ("summer_camp", "Summer Camp"),
            ("spring_eggstravaganza", "The Spring Eggstravaganza"), ("birthday_bash", "Birthday Bash")];
        let battles = [96, 12370, 12340, 12301, 12302, 12303, 12350, 12310, 12311, 12400, 12360];
        let items = ["{n}Hightops{pl=\"Hightops\"}", "Cozy Cottage Lot", "A Very Long Name for a Fancy Winter Festival Hat",
            "Sprite Wings", "Garden Bench", "Red Kart", "Toy Sword", "Paper Lantern", "Picnic Table", "Sun Hat"];
        let color = |i: usize| egui::ecolor::Hsva::new(i as f32 / 10.0, 0.5, 0.9, 1.0).into();
        Self {
            busy: true, // there is no session to work with, and nothing to wait for
            asked: true,
            in_world: Some(section != "away"),
            section: SECTIONS.iter().find(|(_, label)| label.to_lowercase().starts_with(section))
                .map_or(Section::Quick, |s| s.0),
            result: if section == "away" { vec![] } else { names(&["Gave 1000 coins."]) },
            choices: choices(json!({
                "places": places.map(|n| json!({"name": n, "at": [1.0, 2.0, 3.0]})),
                "events": events.map(|(key, name)| json!({"key": key, "name": name})),
                "battles": battles.map(|id| json!({"id": id, "name": "Boss"})),
            })).ok(),
            marks: Some(names(&["home", "fishing dock"])),
            found: Some(Rows {
                rows: items.iter().enumerate().map(|(i, name)| Found {
                    item_id: i as i32,
                    name: clean_name(name, i as i32),
                    picture: (i % 4 != 3).then(|| egui::ColorImage::filled([32, 32], color(i))),
                }).collect(),
                total: 120,
                page_size: 50,
            }),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(super) fn loaded(&self) -> bool {
        self.choices.is_some() && self.in_world.is_some()
    }
}

fn go(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label)).clicked()
}

fn card(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(SEA).corner_radius(10).inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.vertical(draw); // columns stretch their widgets
    });
}

/// A text box with its button. Enter presses the button and keeps the cursor in the box.
fn line_and_button(ui: &mut Ui, text: &mut String, hint: &str, label: &str, ready: bool) -> bool {
    ui.horizontal(|ui| {
        let line = ui.add(egui::TextEdit::singleline(text).hint_text(RichText::new(hint).color(SOFT)).char_limit(MAX_TEXT)
            .desired_width((ui.available_width() - 80.0).max(60.0)));
        let enter = line.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter { line.request_focus(); }
        let filled = ready && !text.trim().is_empty();
        go(ui, label, filled) || enter && filled
    }).inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_is_one_short_line_without_the_leading_word() {
        assert_eq!(tidy(" realm coins 5 ").unwrap(), "coins 5");
        assert_eq!(tidy("REALM  heal").unwrap(), "heal");
        assert_eq!(tidy("realmish").unwrap(), "realmish");
        for bad in ["", "   ", "coins 5\ncoins 5", "heal\t", &"x".repeat(201), &"é".repeat(101)] {
            assert!(tidy(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn clicks_queue_up_to_a_limit_and_a_refusal_drops_the_rest() {
        let mut cheats = Cheats::default();
        assert!(!cheats.run("heal\nheal") && !cheats.waiting() && cheats.failed);
        for _ in 0..20 { cheats.run("heal"); }
        assert_eq!(cheats.queue.len(), MAX_QUEUE);
        cheats.fail("Admin 409: Enter the world with your character first.");
        assert!(!cheats.waiting() && cheats.in_world == Some(false));
        cheats.fail("Admin 503: this server has no content folder");
        assert_eq!(cheats.result, ["this server has no content folder"]);
        cheats.tell(Told::Ran(vec!["Gave 5 coins.".into()]));
        assert!(!cheats.failed && cheats.in_world == Some(true));
    }

    #[test]
    fn answers_names_and_lists_read_plainly() {
        assert_eq!(answer(&json!({"ok": true, "lines": ["Gave 5 coins."]})).unwrap(), ["Gave 5 coins."]);
        assert_eq!(answer(&json!({"ok": true, "lines": []})).unwrap(), ["Done. Look in the game."]);
        assert!(answer(&json!({"lines": ["Gave 5 coins."]})).is_err());
        assert_eq!(clean_name("{n}Hightops{pl=\"Hightops\"}", 4), "Hightops");
        assert_eq!(clean_name("{n}", 4), "Item 4");
        let marks = ["Marks: home (zone 0, -12, 34); my shop (zone 2, 1, 2).".to_owned()];
        assert_eq!(spots(&marks), ["home", "my shop"]);
        assert!(spots(&["No marks yet; realm mark <name> saves where you stand.".into()]).is_empty());
        let all = choices(json!({
            "places": [{"name": "Table", "at": [1, 2, 3]}, {"name": "Sanctuary", "at": [0, 0, 0]}, {"name": "Table", "at": [4, 5, 6]}],
            "battles": [{"id": 96, "name": "Troll Summoner"}, {"id": 7, "name": "New Boss"}],
            "events": [{"key": "snow_days", "name": "Snow Days"}],
        })).unwrap();
        let places: Vec<_> = all.places.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(places, ["Sanctuary", "Table (1)", "Table (2)"]);
        assert_eq!(all.places[2].at, [4.0, 5.0, 6.0]);
        let battles: Vec<_> = all.battles.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(battles, ["New Boss", "Troll Summoner Madness"]);
    }

    #[test]
    fn pictures_are_small_pngs_or_nothing() {
        let png = |side: u32| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(side, side).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            bytes.into_inner().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        assert_eq!(picture(&png(32)).unwrap().size, [32, 32]);
        assert!(picture(&png(257)).is_none());
        assert!(picture(&"0".repeat(2 * MAX_PICTURE + 2)).is_none());
        for bad in ["", "abc", "zz", "é", "89504e47"] {
            assert!(picture(bad).is_none(), "{bad}");
        }
    }
}
