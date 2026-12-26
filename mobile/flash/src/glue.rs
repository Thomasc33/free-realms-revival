//! A little ActionScript that `convert` adds to the main movie. The original client calls a
//! function by its path (`GuiFlashCtrlInvoke` 00841c20) and sets variables the same way. Ruffle
//! only lets the host call what a movie registered itself, so these three register for it.
//!
//! It also gives the player the name of the original. 251 of the movies ask for it
//! (`frRunningInGame`), and show their makers' sample data to any other player.
//!
//! And it answers texts at once. The minigames' `SoeStringLookupFreeRealms` sends `StringById` or
//! `StringByName` and returns `mLastString` in the next breath: the original client has called
//! `OnString` by then. Ruffle hands a command over only after the script, so reading
//! `mLastString` asks the host for the answer instead.
use ruffle_core::swf::{
    SwfStr,
    avm1::{
        types::{Action, DefineFunction, If, Jump, Value},
        write::Writer,
    },
};

/// `call(object, name, arguments)`: a path's function, on its object, with a list.
pub const CALL: &str = "frHostCall";
/// `set(object, name, [value])`.
pub const SET: &str = "frHostSet";
/// `get(object, name)`.
pub const GET: &str = "frHostGet";

/// `ExternalInterface.call(TEXT, last)`: the text just asked for, else `last`.
pub const TEXT: &str = "frHostText";
/// `ExternalInterface.call(CUT)`: the value on its way to the host was too deep or too large.
pub const CUT: &str = "frHostCut";
/// `ExternalInterface.call(BEAT)`: the scripts still run. Also the name of the function that says so.
pub const BEAT: &str = "frHostBeat";
/// Copies a value for the host, without what is too deep: see `plain`.
const PLAIN: &str = "frHostPlain";
/// How many more values the copy may have.
const LEFT: &str = "frHostLeft";
/// (R) The boards the game reads are lists of lists of objects.
const MOST_DEEP: i32 = 8;
const MOST_VALUES: i32 = 10_000;
/// Where the last text is kept when the host has no newer one.
const LAST: &str = "frLastString";

fn text(s: &str) -> Value<'_> {
    Value::Str(SwfStr::from_utf8_str(s))
}

/// Bytecode under construction.
#[derive(Default)]
struct Code(Vec<u8>);

impl Code {
    fn push(mut self, values: &[Value]) -> Self {
        Writer::new(&mut self.0).write_push(values).expect("memory takes every write");
        self
    }

    fn then(mut self, actions: &[Action]) -> Self {
        let mut writer = Writer::new(&mut self.0);
        for action in actions {
            writer.write_action(action).expect("memory takes every write");
        }
        self
    }

    fn variable(self, name: &str) -> Self {
        self.push(&[text(name)]).then(&[Action::GetVariable])
    }

    /// The object at the path in the parameter `o`.
    fn object(self) -> Self {
        self.variable("o").then(&[Action::GetVariable])
    }

    fn member(self, name: &str) -> Self {
        self.push(&[text(name)]).then(&[Action::GetMember])
    }

    fn join(mut self, code: Self) -> Self {
        self.0.extend(code.0);
        self
    }

    /// Run `code` if the value on the stack is true.
    fn when(self, code: Self) -> Self {
        let offset = code.0.len() as i16;
        self.then(&[Action::Not, Action::If(If { offset })]).join(code)
    }

    /// `_global[name] = value`
    fn global(self, name: &str, value: Self) -> Self {
        self.variable("_global").push(&[text(name)]).join(value).then(&[Action::SetMember])
    }

    /// `_global.LEFT = MOST_VALUES; return PLAIN(value, MOST_DEEP)`
    fn answer(value: Self) -> Vec<u8> {
        let most = Self::default().push(&[Value::Int(MOST_VALUES)]);
        let code = Self::default().global(LEFT, most).push(&[Value::Int(MOST_DEEP)]).join(value);
        code.push(&[Value::Int(2), text(PLAIN)]).then(&[Action::CallFunction, Action::Return]).0
    }
}

/// The body of `PLAIN(v, d)`. Ruffle's `Value::from_avm1` follows a value to its end, and an object
/// that contains itself (chess: `Player.Enemy.Enemy`) has none: the stack overflows, which ends the
/// app. So the host gets a copy that is `d` deep, with nothing in place of the rest.
fn plain() -> Vec<u8> {
    use Action::{
        CallFunction, CallMethod, Decrement, DefineLocal, Enumerate2, Equals2, GetMember, InitArray,
        InitObject, InstanceOf, Less2, Or, Pop, Return, SetMember, StackSwap, Subtract, TypeOf,
    };
    let code = Code::default;
    // if (!(typeof v == "object" || typeof v == "function")) return v;
    let mut out = code().variable("v").then(&[TypeOf]).push(&[text("object")]).then(&[Equals2]);
    out = out.variable("v").then(&[TypeOf]).push(&[text("function")]).then(&[Equals2, Or, Action::Not]);
    out = out.when(code().variable("v").then(&[Return]));
    // if (d < 1 || LEFT < 1) { ExternalInterface.call(CUT); return undefined; }
    out = out.variable("d").push(&[Value::Int(1)]).then(&[Less2]);
    out = out.variable(LEFT).push(&[Value::Int(1)]).then(&[Less2, Or]);
    let cut = code().push(&[text(CUT), Value::Int(1)]).variable("flash").member("external");
    let cut = cut.member("ExternalInterface").push(&[text("call")]).then(&[CallMethod, Pop]);
    let cut = cut.push(&[Value::Undefined]).then(&[Return]);
    out = out.when(Code(cut.0.clone()));
    // var c = {}; if (v instanceof Array) c = [];
    out = out.push(&[text("c"), Value::Int(0)]).then(&[InitObject, DefineLocal]);
    out = out.variable("v").variable("Array").then(&[InstanceOf]);
    out = out.when(code().push(&[text("c"), Value::Int(0)]).then(&[InitArray, DefineLocal]));
    // for (var k in v) { _global.LEFT = LEFT - 1; c[k] = PLAIN(v[k], d - 1); }
    out = out.variable("v").then(&[Enumerate2]);
    let next = code().push(&[text("k")]).then(&[StackSwap, DefineLocal]);
    // The host gets every place of a list, empty ones too, and one name can make 2,000,000,000:
    // if (c instanceof Array) { if (c.length < 0 || LEFT < c.length) <cut>; _global.LEFT = LEFT - c.length; }
    let length = || code().variable("c").member("length");
    let places = length().push(&[Value::Int(0)]).then(&[Less2]).variable(LEFT).join(length()).then(&[Less2, Or]);
    let places = places.when(cut).global(LEFT, code().variable(LEFT).join(length()).then(&[Subtract]));
    let done = code().variable("c").variable("Array").then(&[InstanceOf]).when(places);
    // The end of the names is an undefined one.
    let next = next.variable("k").push(&[Value::Undefined]).then(&[Equals2]);
    let next = next.when(done.variable("c").then(&[Return]));
    let next = next.global(LEFT, code().variable(LEFT).then(&[Decrement]));
    let next = next.variable("c").variable("k").variable("d").then(&[Decrement]);
    let next = next.variable("v").variable("k").then(&[GetMember]).push(&[Value::Int(2), text(PLAIN)]);
    let next = next.then(&[CallFunction, SetMember]);
    let jump = code().then(&[Action::Jump(Jump { offset: 0 })]).0.len();
    let back = -((next.0.len() + jump) as i16);
    out.join(next).then(&[Action::Jump(Jump { offset: back })]).0
}

/// The name of the original's player.
const PLAYER: &str = "Scaleform Windows";

/// The bytecode of the added script.
pub fn actions() -> Vec<u8> {
    use Action::{CallMethod, End, GetMember, Pop, Return, SetMember};
    let code = Code::default;
    // return eval(o)[n].apply(eval(o), a)
    let call = code().variable("a").object().push(&[Value::Int(2)]).object().variable("n");
    let call = call.then(&[GetMember]).push(&[text("apply")]).then(&[CallMethod]);
    // eval(o)[n] = a[0]
    let set = code().object().variable("n").variable("a").push(&[Value::Int(0)]);
    let set = set.then(&[GetMember, SetMember]);
    // return eval(o)[n]
    let get = code().object().variable("n").then(&[GetMember]);

    // flash.external.ExternalInterface.call(BEAT)
    let beat = code().push(&[text(BEAT), Value::Int(1)]).variable("flash").member("external");
    let beat = beat.member("ExternalInterface").push(&[text("call")]).then(&[CallMethod, Pop]);

    let mut out = code();
    let exports = [(CALL, Code::answer(call)), (SET, set.0), (GET, Code::answer(get)), (BEAT, beat.0)];
    for (export, body) in exports {
        let function = Action::DefineFunction(DefineFunction {
            name: SwfStr::from_utf8_str(""),
            params: ["o", "n", "a"].map(SwfStr::from_utf8_str).into(),
            actions: &body,
        });
        // flash.external.ExternalInterface.addCallback(export, null, function)
        out = out
            .then(&[function])
            .push(&[Value::Null, text(export), Value::Int(3)])
            .variable("flash")
            .member("external")
            .member("ExternalInterface")
            .push(&[text("addCallback")])
            .then(&[CallMethod, Pop]);
    }
    let plain = plain();
    let plain = Action::DefineFunction(DefineFunction {
        name: SwfStr::from_utf8_str(""),
        params: ["v", "d"].map(SwfStr::from_utf8_str).into(),
        actions: &plain,
    });
    out = out.global(PLAIN, code().then(&[plain]));
    // System.capabilities.addProperty("manufacturer", function() { return PLAYER; }, null)
    let player = code().push(&[text(PLAYER)]).then(&[Return]);
    let player = Action::DefineFunction(DefineFunction {
        name: SwfStr::from_utf8_str(""),
        params: Vec::new(),
        actions: &player.0,
    });
    out = out.push(&[Value::Null]).then(&[player]).push(&[text("manufacturer"), Value::Int(3)]);
    out = out.variable("System").member("capabilities").push(&[text("addProperty")]);
    out = out.then(&[CallMethod, Pop]);

    // Object.prototype.addProperty("mLastString",
    //     function() { return flash.external.ExternalInterface.call(TEXT, this.LAST); },
    //     function(a) { this.LAST = a; })
    let read = code().variable("this").member(LAST).push(&[text(TEXT), Value::Int(2)]).variable("flash");
    let read = read.member("external").member("ExternalInterface").push(&[text("call")]);
    let read = read.then(&[CallMethod, Return]);
    let write = code().variable("this").push(&[text(LAST)]).variable("a").then(&[SetMember]);
    for (params, body) in [(vec![SwfStr::from_utf8_str("a")], write), (Vec::new(), read)] {
        out = out.then(&[Action::DefineFunction(DefineFunction {
            name: SwfStr::from_utf8_str(""),
            params,
            actions: &body.0,
        })]);
    }
    out = out.push(&[text("mLastString"), Value::Int(3)]).variable("Object").member("prototype");
    out = out.push(&[text("addProperty")]).then(&[CallMethod, Pop]);
    // ASSetPropFlags(Object.prototype, "mLastString", 1): no `for ... in` may see it.
    out = out.push(&[Value::Int(1), text("mLastString")]).variable("Object").member("prototype");
    out = out.push(&[Value::Int(3), text("ASSetPropFlags")]);
    out.then(&[Action::CallFunction, Pop, End]).0
}
