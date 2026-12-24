//! Folders that the user chose. The system hands out their files one by one, by address instead of path.
use crate::java::Java;
use softpal_core::storage::{Folder, Item};
use std::{
    fs::File,
    io,
    os::fd::{FromRawFd, OwnedFd},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

#[derive(Clone)]
struct Document {
    address: String,
    name: String,
    is_folder: bool,
    modified: SystemTime,
}

/// Where a folder is. One that does not exist yet has a parent and a name.
#[derive(Clone)]
enum Address {
    Known(String),
    New(Documents, String),
}

struct Inner {
    java: Java,
    address: Mutex<Address>,
    /// Asking for the content is slow, so it is remembered.
    content: Mutex<Option<Vec<Document>>>,
}

#[derive(Clone)]
pub struct Documents(Arc<Inner>);

impl Documents {
    pub fn new(java: Java, address: &str) -> Self {
        Self::at(java, Address::Known(address.into()))
    }
    fn at(java: Java, address: Address) -> Self {
        Self(Arc::new(Inner {
            java,
            address: Mutex::new(address),
            content: Mutex::default(),
        }))
    }
    fn call(&self, method: &str, first: &str, second: &str) -> io::Result<String> {
        self.0.java.call(method, first, second)
    }

    /// The address if the folder exists.
    fn address(&self) -> io::Result<String> {
        match &*self.0.address.lock().unwrap() {
            Address::Known(address) => Ok(address.clone()),
            Address::New(..) => Err(io::ErrorKind::NotFound.into()),
        }
    }
    /// Makes the folder if it does not exist.
    fn made(&self) -> io::Result<String> {
        let mut address = self.0.address.lock().unwrap();
        if let Address::New(parent, name) = &*address {
            let made = self.call("createFolder", &parent.made()?, name)?;
            parent.forget_content();
            *address = Address::Known(made)
        }
        match &*address {
            Address::Known(known) => Ok(known.clone()),
            Address::New(..) => unreachable!("the folder was just made"),
        }
    }

    fn forget_content(&self) {
        *self.0.content.lock().unwrap() = None
    }
    fn content(&self) -> io::Result<Vec<Document>> {
        let mut content = self.0.content.lock().unwrap();
        if content.is_none() {
            let list = self.call("listFolder", &self.address()?, "")?;
            *content = Some(list.lines().filter_map(document).collect())
        }
        Ok(content.clone().unwrap_or_default())
    }
    /// Games do not care about upper and lower case.
    fn find(&self, name: &str) -> io::Result<Document> {
        self.content()?
            .into_iter()
            .find(|document| document.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn open_as(&self, address: &str, mode: &str) -> io::Result<File> {
        let number = self.call("openFile", address, mode)?;
        let number = number.parse().map_err(io::Error::other)?;
        // SAFETY: Java gave the open file away, so this is its only owner.
        Ok(unsafe { OwnedFd::from_raw_fd(number) }.into())
    }
}

/// Reads a line of `listFolder`.
fn document(line: &str) -> Option<Document> {
    let mut parts = line.splitn(4, '\t');
    let (address, kind, modified, name) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    Some(Document {
        address: address.into(),
        name: name.into(),
        is_folder: kind == "folder",
        modified: SystemTime::UNIX_EPOCH + Duration::from_millis(modified.parse().ok()?),
    })
}

impl Folder for Documents {
    fn place(&self) -> String {
        match &*self.0.address.lock().unwrap() {
            Address::Known(address) => address.clone(),
            Address::New(parent, name) => format!("{}/{name}", parent.place()),
        }
    }
    fn title(&self) -> String {
        self.call("nameOf", &self.place(), "").unwrap_or_default()
    }
    fn items(&self) -> io::Result<Vec<Item>> {
        self.forget_content();
        Ok(self
            .content()?
            .into_iter()
            .map(|document| Item {
                name: document.name,
                is_folder: document.is_folder,
            })
            .collect())
    }
    fn inside(&self, name: &str) -> Arc<dyn Folder> {
        let address = match self.find(name) {
            Ok(folder) => Address::Known(folder.address),
            Err(_) => Address::New(self.clone(), name.into()),
        };
        Arc::new(Self::at(self.0.java.clone(), address))
    }
    fn open(&self, name: &str) -> io::Result<File> {
        self.open_as(&self.find(name)?.address, "r")
    }
    fn open_to_change(&self, name: &str) -> io::Result<File> {
        let file = self.open_as(&self.find(name)?.address, "rw");
        self.forget_content();
        file
    }
    fn create(&self, name: &str) -> io::Result<File> {
        let address = match self.find(name) {
            Ok(old) => old.address,
            Err(_) => self.call("createFile", &self.made()?, name)?,
        };
        self.forget_content();
        self.open_as(&address, "rwt")
    }
    fn exists(&self, name: &str) -> bool {
        self.find(name).is_ok()
    }
    fn modified(&self, name: &str) -> io::Result<SystemTime> {
        Ok(self.find(name)?.modified)
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let from = self.find(from)?;
        // The system would choose another name if there was such a file.
        if self.exists(to) {
            self.remove(to)?
        }
        let done = self.call("renameFile", &from.address, to);
        self.forget_content();
        done.map(|_| ())
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        let done = self.call("removeFile", &self.find(name)?.address, "");
        self.forget_content();
        done.map(|_| ())
    }
}
