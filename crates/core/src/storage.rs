//! Folders with the files of a game. Usually they are on the disk, but some systems only hand out single files.
use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::SystemTime,
};

pub struct Item {
    pub name: String,
    pub is_folder: bool,
}

pub trait Folder: Send + Sync {
    /// Identifies the folder among all others.
    fn place(&self) -> String;
    fn title(&self) -> String;
    fn items(&self) -> io::Result<Vec<Item>>;
    /// A folder in this one. It is made as soon as something is written to it.
    fn inside(&self, name: &str) -> Arc<dyn Folder>;
    fn open(&self, name: &str) -> io::Result<File>;
    /// Opens a file to change parts of it.
    fn open_to_change(&self, name: &str) -> io::Result<File>;
    /// Makes an empty file, also in place of an old one.
    fn create(&self, name: &str) -> io::Result<File>;
    fn exists(&self, name: &str) -> bool;
    fn modified(&self, name: &str) -> io::Result<SystemTime>;
    /// Takes the place of a file that already has the new name.
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    fn remove(&self, name: &str) -> io::Result<()>;

    fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let mut bytes = vec![];
        self.open(name)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    /// Writes a whole file. The old one stays until the new one is complete.
    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let new = format!("{}.tmp", name.rsplit_once('.').map_or(name, |n| n.0));
        self.create(&new)?.write_all(bytes)?;
        self.rename(&new, name)
    }
}

/// A folder of the file system.
pub struct Disk(pub PathBuf);

impl Folder for Disk {
    fn place(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
    fn title(&self) -> String {
        let real = self.0.canonicalize().unwrap_or_else(|_| self.0.clone());
        real.file_name()
            .unwrap_or(real.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    fn items(&self) -> io::Result<Vec<Item>> {
        std::fs::read_dir(&self.0)?
            .map(|entry| {
                let entry = entry?;
                Ok(Item {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    is_folder: entry.path().is_dir(),
                })
            })
            .collect()
    }
    fn inside(&self, name: &str) -> Arc<dyn Folder> {
        Arc::new(Self(self.0.join(name)))
    }
    fn open(&self, name: &str) -> io::Result<File> {
        File::open(self.0.join(name))
    }
    fn open_to_change(&self, name: &str) -> io::Result<File> {
        File::options().write(true).open(self.0.join(name))
    }
    fn create(&self, name: &str) -> io::Result<File> {
        std::fs::create_dir_all(&self.0)?;
        File::create(self.0.join(name))
    }
    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
    fn modified(&self, name: &str) -> io::Result<SystemTime> {
        std::fs::metadata(self.0.join(name))?.modified()
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        std::fs::rename(self.0.join(from), self.0.join(to))
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.0.join(name))
    }
}

/// A file by its folder and name.
#[derive(Clone)]
pub struct Location {
    pub folder: Arc<dyn Folder>,
    pub name: String,
}
impl Location {
    pub fn open(&self) -> io::Result<File> {
        self.folder.open(&self.name)
    }
}
impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.folder.place() == other.folder.place()
    }
}
impl fmt::Debug for Location {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.folder.place(), self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_are_replaced_as_a_whole() {
        let dir = std::env::temp_dir().join(format!("softpal-storage-{}", std::process::id()));
        let folder = Disk(dir.clone()).inside("save");
        assert!(folder.items().is_err() && !folder.exists("a.dat"));
        folder.write("a.dat", b"first").unwrap();
        folder.write("a.dat", b"2").unwrap();
        folder.write("no extension", b"3").unwrap();
        assert_eq!(folder.read("a.dat").unwrap(), b"2");
        let mut names: Vec<_> = folder.items().unwrap().into_iter().map(|i| i.name).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["a.dat", "no extension"]);
    }
}
