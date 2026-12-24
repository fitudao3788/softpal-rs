//! What only Java can do, by way of the methods of `PlayerActivity`.
use crate::storage::Documents;
use jni::{
    JavaVM, jni_sig,
    objects::{JObject, JString},
    strings::JNIString,
};
use softpal_core::storage::Folder;
use softpal_player::System;
use std::{io, sync::Arc};
use winit::platform::android::activity::AndroidApp;

#[derive(Clone)]
pub struct Java {
    app: AndroidApp,
}

impl Java {
    pub fn new(app: AndroidApp) -> Self {
        Self { app }
    }

    /// Calls a method that takes two texts and returns one, or null if it did not work. Java has written down why.
    pub fn call(&self, method: &str, first: &str, second: &str) -> io::Result<String> {
        // SAFETY: the pointer comes from the system and stays valid as long as the process runs.
        let vm = unsafe { JavaVM::from_raw(self.app.vm_as_ptr().cast()) };
        let answer = vm.attach_current_thread(|env| -> jni::errors::Result<Option<String>> {
            // SAFETY: the activity exists as long as `app`, which owns the reference.
            let activity = unsafe { JObject::from_raw(env, self.app.activity_as_ptr().cast()) };
            let (first, second) = (env.new_string(first)?, env.new_string(second)?);
            let answer = env
                .call_method(
                    &activity,
                    JNIString::new(method),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[(&first).into(), (&second).into()],
                )?
                .l()?;
            if answer.is_null() {
                return Ok(None);
            }
            let answer = env.cast_local::<JString>(answer)?;
            Ok(Some(String::from(answer.mutf8_chars(env)?)))
        });
        answer
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other(format!("{method} did not work")))
    }
}

impl System for Java {
    fn choose_folder(&self) -> Option<String> {
        self.call("chooseFolder", "", "").ok()
    }
    fn folder(&self, place: &str) -> Arc<dyn Folder> {
        Arc::new(Documents::new(self.clone(), place))
    }
    fn refresh(&self, most: u32) -> Option<u32> {
        self.call("chooseRefreshRate", &most.to_string(), "")
            .ok()?
            .parse()
            .ok()
    }
}
