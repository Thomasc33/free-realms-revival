//! Where a movie's own files come from: other movies, images and fonts, all from the packs.
use crate::{
    convert::{Sources, dds_to_png, to_swf},
    grids,
};
use fr_assets::Packs;
use ruffle_core::{
    backend::navigator::{
        ErrorResponse, NavigationMethod, NavigatorBackend, NullExecutor, NullSpawner, OwnedFuture, Request,
        SuccessResponse, async_return, create_fetch_error,
    },
    indexmap::IndexMap,
    loader::Error,
    socket::{ConnectionState, SocketAction, SocketHandle},
    swf,
};
use ruffle_render_wgpu::slices::Slices;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::VecDeque,
    future::{Future, poll_fn},
    rc::Rc,
    sync::Arc,
    task::{Poll, Waker},
    time::Duration,
};

/// Finds a file by the name a movie uses for it.
pub trait Files {
    /// A file of the packs, such as `gfxfontlib.gfx` or `img123.dds`.
    fn read(&self, name: &str) -> Option<Vec<u8>>;

    /// The player's language for a text name (`Resources/CodeStringMappings.txt` has its number).
    fn text(&self, _name: &str) -> Option<String> {
        None
    }

    /// The player's language for a text number (`Global.Text.<number>`).
    fn text_by_id(&self, _id: i32) -> Option<String> {
        None
    }

    /// An image the client itself supplies: an `img://` or `imgps://` address (`GuiFlashCtrlBindImage`
    /// 00844c00), or another scheme the movie uses. A DDS or a PNG.
    fn image(&self, _address: &str) -> Option<Vec<u8>> {
        None
    }
}

impl Files for Packs {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        Packs::read(self, name).ok()
    }
}

/// Every movie lives here, so that relative names resolve. Nothing is ever read from it.
pub const HOME: &str = "http://game.invalid/";

/// The movie `name` as a SWF. The files say `.swf` where the packs have `.gfx`.
pub fn movie(files: &dyn Files, name: &str, root: bool) -> fr_assets::Result<Vec<u8>> {
    let gfx = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.eq_ignore_ascii_case("swf") => format!("{stem}.gfx"),
        _ => name.into(),
    };
    let bytes = files.read(&gfx).or_else(|| files.read(name));
    let bytes = bytes.ok_or_else(|| fr_assets::Error::Missing(name.into()))?;
    to_swf(&bytes, root, &Sources { image: &|name| files.read(name), text: &|name| files.text(name) })
}

fn is_movie(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, end)| matches!(&*end.to_ascii_lowercase(), "swf" | "gfx"))
}

/// The file that an address names. Some movies were exported with a folder in front of it, and an address has `%20`
/// where a name has a space, as `Ice Tree.gfx` of tower defense.
fn file_name(path: &str) -> Option<String> {
    Some(path.rsplit('/').next()?.split('?').next()?.replace("%20", " "))
}

fn load(files: &dyn Files, slices: &Slices, url: &str) -> Option<Vec<u8>> {
    let bytes = match url.strip_prefix(HOME) {
        Some(path) => {
            let name = &*file_name(path)?;
            if is_movie(name) {
                let movie = movie(files, name, false).ok()?;
                grids::find(&movie, slices);
                return Some(movie);
            }
            files.read(name)?
        }
        None => files.image(url)?,
    };
    if bytes.starts_with(b"DDS ") { dds_to_png(&bytes).ok() } else { Some(bytes) }
}

/// (R) What `Again` may hold. An enemy of tower defense has up to 10 MB.
const MOST_KEPT: usize = 24 << 20;

/// The last files that scripts asked for, ready to use. Tower defense loads an enemy's movie for each
/// one that appears, and converting it takes 60 to 200 ms.
#[derive(Default)]
struct Again {
    /// The last used is the last.
    kept: Vec<(String, Vec<u8>)>,
}

impl Again {
    fn find(&mut self, url: &str) -> Option<Vec<u8>> {
        let at = self.kept.iter().position(|(name, _)| name == url)?;
        self.kept[at..].rotate_left(1);
        self.kept.last().map(|(_, bytes)| bytes.clone())
    }

    fn note(&mut self, url: &str, bytes: &[u8]) {
        if bytes.len() > MOST_KEPT {
            return;
        }
        self.kept.push((url.into(), bytes.into()));
        while self.kept.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > MOST_KEPT {
            self.kept.remove(0);
        }
    }
}

/// Loads that wait for their turn. A script may ask for a hundred movies in one line (tower
/// defense does), and converting them there would stop the picture for seconds.
#[derive(Clone, Default)]
pub struct Queue(Rc<RefCell<VecDeque<Waker>>>);

impl Queue {
    /// Let the next load go on. False when none waits.
    pub fn next(&self) -> bool {
        let next = self.0.borrow_mut().pop_front();
        next.map(Waker::wake).is_some()
    }

    fn turn(&self) -> impl Future<Output = ()> + 'static {
        let (queue, mut waited) = (self.0.clone(), false);
        poll_fn(move |cx| {
            if std::mem::replace(&mut waited, true) {
                return Poll::Ready(());
            }
            queue.borrow_mut().push_back(cx.waker().clone());
            Poll::Pending
        })
    }
}

pub struct Navigator {
    files: Rc<dyn Files>,
    queue: Queue,
    slices: Arc<Slices>,
    spawner: NullSpawner,
    room: Rc<Room>,
    again: Rc<RefCell<Again>>,
}

/// What loads may still bring in. A missing file counts too, or a script could ask for it for ever.
pub struct Room {
    bytes: Cell<usize>,
    files: Cell<usize>,
}

impl Room {
    pub fn new(bytes: usize, files: usize) -> Rc<Self> {
        Rc::new(Self { bytes: bytes.into(), files: files.into() })
    }

    pub fn is_full(&self) -> bool {
        self.bytes.get() == 0 || self.files.get() == 0
    }

    pub fn open_up(&self) {
        self.bytes.set(usize::MAX);
        self.files.set(usize::MAX);
    }

    fn take(&self, bytes: usize) {
        self.bytes.set(self.bytes.get().saturating_sub(bytes));
        self.files.set(self.files.get().saturating_sub(1));
    }
}

impl Navigator {
    pub fn new(files: Rc<dyn Files>, slices: Arc<Slices>, queue: Queue, room: Rc<Room>, executor: &NullExecutor) -> Self {
        Self { files, slices, queue, room, again: Rc::default(), spawner: executor.spawner() }
    }
}

impl NavigatorBackend for Navigator {
    /// A movie must not open web pages.
    fn navigate_to_url(&self, _: &str, _: &str, _: Option<(NavigationMethod, IndexMap<String, String>)>) {}

    fn fetch(&self, request: Request) -> OwnedFuture<Box<dyn SuccessResponse>, ErrorResponse> {
        let url = match self.resolve_url(request.url()) {
            Ok(url) => url.to_string(),
            Err(_) => request.url().to_string(),
        };
        let (files, slices, turn) = (self.files.clone(), self.slices.clone(), self.queue.turn());
        let (room, again) = (self.room.clone(), self.again.clone());
        Box::pin(async move {
            turn.await;
            let kept = again.borrow_mut().find(&url);
            let body = kept.or_else(|| {
                let body = load(&*files, &slices, &url).filter(|_| !room.is_full())?;
                again.borrow_mut().note(&url, &body);
                Some(body)
            });
            room.take(body.as_ref().map_or(0, Vec::len));
            // A movie waits for ever for an import that fails, so a missing one arrives empty.
            let status = if body.is_some() { 200 } else { 404 };
            if body.is_none() && !is_movie(&url) {
                return Err(create_fetch_error(&url, "not in the packs"));
            }
            let loaded: Box<dyn SuccessResponse> =
                Box::new(Loaded { url, status, body: Some(body.unwrap_or_default()) });
            Ok(loaded)
        })
    }

    fn resolve_url(&self, url: &str) -> Result<url::Url, url::ParseError> {
        url::Url::parse(HOME)?.join(url)
    }

    fn spawn_future(&mut self, future: OwnedFuture<(), Error>) {
        self.spawner.spawn_local(future);
    }

    fn pre_process_url(&self, url: url::Url) -> url::Url {
        url
    }

    /// The movies carry a network mode for their makers' tests. Here it always fails.
    fn connect_socket(
        &mut self,
        _host: String,
        _port: u16,
        _timeout: Duration,
        handle: SocketHandle,
        _receiver: async_channel::Receiver<Vec<u8>>,
        sender: async_channel::Sender<SocketAction>,
    ) {
        let _ = sender.try_send(SocketAction::Connect(handle, ConnectionState::Failed));
    }
}

struct Loaded {
    url: String,
    status: u16,
    body: Option<Vec<u8>>,
}

impl SuccessResponse for Loaded {
    fn url(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.url)
    }

    fn set_url(&mut self, url: String) {
        self.url = url;
    }

    fn body(self: Box<Self>) -> OwnedFuture<Vec<u8>, Error> {
        async_return(Ok(self.body.unwrap_or_default()))
    }

    fn text_encoding(&self) -> Option<&'static swf::Encoding> {
        None
    }

    fn status(&self) -> u16 {
        self.status
    }

    fn redirected(&self) -> bool {
        false
    }

    fn next_chunk(&mut self) -> OwnedFuture<Option<Vec<u8>>, Error> {
        async_return(Ok(self.body.take()))
    }

    fn expected_length(&self) -> Result<Option<u64>, Error> {
        Ok(self.body.as_ref().map(|body| body.len() as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_back_to_the_files_name() {
        let home = url::Url::parse(HOME).unwrap();
        for (asked, name) in [("EnemySwfs/Ice Tree.swf", "Ice Tree.swf"), ("tower0u0.swf?again=1", "tower0u0.swf")] {
            let address = home.join(asked).unwrap().to_string();
            assert_eq!(file_name(address.strip_prefix(HOME).unwrap()).as_deref(), Some(name));
        }
    }
}
