//! From the list of games into a game and back.
use super::*;

/// The game that was running when the system took the screen away, and the place in it.
const STOPPED: &str = "stopped.dat";

impl App {
    /// The system may end the player at any time from now on.
    pub(super) fn keep_place(&mut self) {
        let (Some(engine), Some(library)) = (&self.engine, &self.library) else {
            return;
        };
        let Some(place) = engine.place() else {
            return self.forget_place();
        };
        let kept = [self.game.as_bytes(), b"\n", &place].concat();
        if let Err(error) = library.folder.write(STOPPED, &kept) {
            eprintln!("{STOPPED}: {error}")
        }
    }

    fn forget_place(&self) {
        if let Some(library) = &self.library {
            let _ = library.folder.remove(STOPPED);
        }
    }

    /// Goes on with the game that the system ended.
    pub(crate) fn go_on(&mut self) {
        let kept = self.library.as_ref().and_then(|l| l.folder.read(STOPPED).ok());
        let Some(kept) = kept else { return };
        // If this fails, the next start has to work.
        self.forget_place();
        let Some(end) = kept.iter().position(|b| *b == b'\n') else {
            return;
        };
        self.play(&String::from_utf8_lossy(&kept[..end]));
        let Some(engine) = &mut self.engine else { return };
        match engine.go_to(&kept[end + 1..]) {
            Ok(now) => self.clock = Duration::from_millis(now),
            Err(error) => {
                eprintln!("{error}");
                self.say("続きから再開できませんでした")
            }
        }
    }

    /// Starts a game of the list.
    pub(super) fn play(&mut self, place: &str) {
        let Some(library) = &self.library else { return };
        let (size, folder) = ((width(), height()), library.system.folder(place));
        let (title, save) = (folder.title(), folder.inside("save"));
        let engine = Engine::open(folder, save.clone());
        // What paints has the size of the old game.
        self.renew |= size != (width(), height());
        match engine {
            Ok(engine) => (self.engine, self.game) = (Some(engine), place.into()),
            Err(error) => return self.ui.open(Panel::Message(format!("{title}: {error}"), false)),
        }
        self.audio = audio::Audio::new();
        self.title = title;
        self.set_caption(self.title.clone());
        // Without a keyboard only the list leads to the settings, so those count for all games.
        if !MOBILE {
            let settings = self.settings.of_game(save);
            self.use_settings(settings)
        }
        self.begin_anew();
        self.ui.close();
        self.measure();
        if let Some(Err(error)) = self.library.as_mut().map(|l| l.played(place)) {
            self.say(&error)
        }
    }

    /// The game is over: back to the list, or out if there is none.
    pub(super) fn leave(&mut self, el: &ActiveEventLoop) {
        let Some(library) = &self.library else {
            return el.exit();
        };
        let settings = Settings::load(library.folder.clone());
        if let Some(mut engine) = self.engine.take() {
            engine.save_system()
        }
        self.forget_place();
        self.audio = None;
        self.set_caption(NAME.into());
        self.use_settings(settings);
        self.begin_anew();
        if let Some(v) = &self.view {
            v.window.set_ime_allowed(false)
        }
        self.ui.close();
    }

    pub(super) fn set_caption(&mut self, caption: String) {
        self.caption = caption;
        if let Some(v) = &self.view {
            v.window.set_title(&self.caption)
        }
    }

    fn use_settings(&mut self, mut settings: Settings) {
        self.opt.adjust(&mut settings);
        self.renew |= !self.broken && settings.choice != self.settings.choice;
        self.settings = settings
    }

    /// Nothing of the last game or the list goes on.
    fn begin_anew(&mut self) {
        // The whole time since the start of the player stays the same.
        self.rested += std::mem::take(&mut self.clock);
        self.release_all();
        (self.shown, self.tween, self.motion) = (None, None, Motion::default());
        (self.pointer, self.typing, self.debug) = (None, false, Debug::default());
        (self.nudge, self.wish, self.ended, self.dirty) = (0, None, false, true);
    }

    /// Asks for a folder. The answer takes a while, and the window may be gone meanwhile.
    pub(super) fn choose_games(&mut self) {
        let Some(library) = &self.library else { return };
        let (send, get) = channel();
        let system = library.system.clone();
        std::thread::spawn(move || {
            let _ = send.send(system.choose_folder());
        });
        self.chosen = Some(get);
    }

    /// Adds what was chosen.
    pub(super) fn add_chosen(&mut self) {
        let Some(answer) = self.chosen.as_ref().map(Receiver::try_recv) else {
            return;
        };
        if answer == Err(TryRecvError::Empty) {
            return;
        }
        self.chosen = None;
        if let Ok(Some(place)) = answer {
            self.change_library(|l| l.add(&place))
        }
    }

    pub(super) fn change_library(&mut self, change: impl FnOnce(&mut Library) -> Result<String, String>) {
        match self.library.as_mut().map(change) {
            Some(Ok(done)) if !done.is_empty() => self.say(&done),
            Some(Err(error)) => self.ui.open(Panel::Message(error, false)),
            _ => {}
        }
    }
}
