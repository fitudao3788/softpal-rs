//! The games that were added to the list, which systems without a command line start from.
use softpal_core::storage::Folder;
use std::{path::PathBuf, sync::Arc};

const FILE: &str = "games.txt";

/// What the list of games needs from the system.
pub trait System: Send + Sync {
    /// Lets the user choose a folder and waits for it. `None` if none was chosen.
    fn choose_folder(&self) -> Option<String>;
    /// The folder of a place that was chosen before.
    fn folder(&self, place: &str) -> Arc<dyn Folder>;
    /// Asks for so many pictures a second at most. Returns how many the screen can show, if the system has to be asked.
    fn refresh(&self, _most: u32) -> Option<u32> {
        None
    }
}

pub struct Entry {
    pub place: String,
    pub title: String,
    /// Seconds since 1970, `None` if it was never played from the list.
    pub played: Option<i64>,
    /// The folder can be read and holds a game.
    pub present: bool,
}
impl Entry {
    fn new(folder: &dyn Folder, played: Option<i64>) -> Self {
        Self {
            place: folder.place(),
            title: folder.title(),
            present: is_game(folder),
            played,
        }
    }
    /// What there is to say about the game besides its title.
    pub fn note(&self) -> String {
        if !self.present {
            return "フォルダーが見つかりません".into();
        }
        self.played
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .map_or("まだ遊んでいません".into(), |time| {
                let day = jiff::ZonedDateTime::new(time, jiff::tz::TimeZone::system());
                format!("最後に遊んだ日 {}", day.strftime("%Y/%m/%d"))
            })
    }
}

pub struct Library {
    /// Where the list and the settings of the player are.
    pub folder: Arc<dyn Folder>,
    pub system: Arc<dyn System>,
    /// The game played last comes first.
    pub games: Vec<Entry>,
}

impl Library {
    pub fn load(folder: Arc<dyn Folder>, system: Arc<dyn System>) -> Self {
        let kept = folder.read(FILE).unwrap_or_default();
        let games = String::from_utf8_lossy(&kept)
            .lines()
            .filter_map(|line| {
                let (played, game) = line.split_once('\t')?;
                Some(Entry::new(&*system.folder(game), played.parse().ok()))
            })
            .collect();
        Self {
            folder,
            system,
            games,
        }
    }

    fn store(&self) -> Result<(), String> {
        let lines: String = self
            .games
            .iter()
            .map(|game| {
                let played = game.played.map_or("-".into(), |t| t.to_string());
                format!("{played}\t{}\n", game.place)
            })
            .collect();
        self.folder
            .write(FILE, lines.as_bytes())
            .map_err(|error| format!("ゲーム一覧を保存できません: {error}"))
    }

    /// Adds the game in a folder, or all games in the folders right below. Returns what to tell.
    pub fn add(&mut self, place: &str) -> Result<String, String> {
        let found = find_games(self.system.folder(place));
        if found.is_empty() {
            return Err("ゲームが見つかりません。\n.pac ファイルがあるフォルダーを選んでください。".into());
        }
        // The list is kept as lines of text.
        if found.iter().any(|game| game.place().contains(['\n', '\r'])) {
            return Err("フォルダーの名前に使えない文字があります。".into());
        }
        let new: Vec<_> = found
            .into_iter()
            .filter(|game| !self.games.iter().any(|known| same(&known.place, &game.place())))
            .collect();
        if new.is_empty() {
            return Err("すでに一覧にあります。".into());
        }
        let count = new.len();
        self.games
            .splice(0..0, new.into_iter().map(|game| Entry::new(&*game, None)));
        self.store()?;
        Ok(format!("{count} 本のゲームを追加しました"))
    }

    /// Takes a game off the list. Its files stay.
    pub fn forget(&mut self, place: &str) -> Result<(), String> {
        self.games.retain(|game| game.place != place);
        self.store()
    }

    /// Remembers that a game is played now.
    pub fn played(&mut self, place: &str) -> Result<(), String> {
        if let Some(at) = self.games.iter().position(|game| game.place == place) {
            self.games[..=at].rotate_right(1);
            self.games[0].played = Some(jiff::Timestamp::now().as_second())
        }
        self.store()
    }
}

/// Whether a folder has the archives of a game.
pub fn is_game(folder: &dyn Folder) -> bool {
    folder.items().is_ok_and(|items| {
        items
            .iter()
            .any(|item| item.name.to_ascii_lowercase().ends_with(".pac"))
    })
}

fn find_games(folder: Arc<dyn Folder>) -> Vec<Arc<dyn Folder>> {
    if is_game(&*folder) {
        return vec![folder];
    }
    let mut below = folder.items().unwrap_or_default();
    below.sort_by(|a, b| a.name.cmp(&b.name));
    below
        .iter()
        .filter(|item| item.is_folder)
        .map(|item| folder.inside(&item.name))
        .filter(|inner| is_game(&**inner))
        .collect()
}

/// Android names a folder also by the one through which it was chosen.
fn same(a: &str, b: &str) -> bool {
    let own = |place: &str| place.rsplit("/document/").next().map(PathBuf::from);
    own(a) == own(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use softpal_core::storage::Disk;

    struct Games(PathBuf);
    impl Games {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("softpal-library-{}-{name}", std::process::id()));
            for game in ["games/一つ目", "games/二つ目"] {
                std::fs::create_dir_all(dir.join(game)).unwrap();
                std::fs::write(dir.join(game).join("DATA.PAC"), "").unwrap();
            }
            std::fs::create_dir_all(dir.join("games/別のもの")).unwrap();
            Self(dir)
        }
    }
    impl Drop for Games {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    struct Computer;
    impl System for Computer {
        fn choose_folder(&self) -> Option<String> {
            None
        }
        fn folder(&self, place: &str) -> Arc<dyn Folder> {
            Arc::new(Disk(place.into()))
        }
    }
    impl Games {
        fn library(&self) -> Library {
            Library::load(Arc::new(Disk(self.0.join("list"))), Arc::new(Computer))
        }
        fn place(&self, name: &str) -> String {
            Disk(self.0.join(name)).place()
        }
    }
    fn titles(library: &Library) -> Vec<&str> {
        library.games.iter().map(|g| &*g.title).collect()
    }

    #[test]
    fn games_come_back_with_the_last_one_first() {
        let folder = Games::new("order");
        let mut library = folder.library();
        assert!(library.games.is_empty());
        library.add(&folder.place("games/一つ目")).unwrap();
        library.add(&folder.place("games")).unwrap();
        assert_eq!(titles(&library), ["二つ目", "一つ目"]);
        assert_eq!(library.games[1].note(), "まだ遊んでいません");
        let first = library.games[1].place.clone();
        library.played(&first).unwrap();

        let library = folder.library();
        assert_eq!(titles(&library), ["一つ目", "二つ目"]);
        assert!(library.games[0].note().starts_with("最後に遊んだ日 20"));
        assert_eq!(library.games[1].played, None);
    }

    #[test]
    fn only_new_games_are_added() {
        let folder = Games::new("new");
        let mut library = folder.library();
        assert!(library.add(&folder.place("games/別のもの")).is_err());
        assert!(library.add(&folder.place("games/ない")).is_err());
        library.add(&folder.place("games")).unwrap();
        assert!(library.add(&folder.place("games")).is_err());
        assert_eq!(library.games.len(), 2);
    }

    #[test]
    fn forgetting_leaves_the_files() {
        let folder = Games::new("forget");
        let mut library = folder.library();
        library.add(&folder.place("games")).unwrap();
        let first = library.games[0].place.clone();
        library.forget(&first).unwrap();
        assert!(is_game(&Disk(folder.0.join("games/一つ目"))));
        assert_eq!(titles(&folder.library()), ["二つ目"]);
    }

    #[test]
    fn missing_folders_stay_on_the_list() {
        let folder = Games::new("missing");
        folder.library().add(&folder.place("games/一つ目")).unwrap();
        std::fs::remove_dir_all(folder.0.join("games")).unwrap();
        let library = folder.library();
        assert!(!library.games[0].present);
        assert_eq!(library.games[0].note(), "フォルダーが見つかりません");
    }

    #[test]
    fn the_way_to_a_folder_does_not_matter() {
        let (one, two) = (
            "content://x/tree/A/document/A%2FB",
            "content://x/tree/A%2FB/document/A%2FB",
        );
        assert!(same(one, two) && !same(one, "content://x/tree/A/document/A"));
        assert!(same("C:/a", "C:/a") && !same("C:/a", "C:/b"));
    }
}
