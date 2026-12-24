//! The start of the player on Android, where it is a library that the system loads.
#![cfg(target_os = "android")]
use java::Java;
use std::sync::Arc;
use winit::{
    event_loop::EventLoop,
    platform::android::{EventLoopBuilderExtAndroid, activity::AndroidApp},
};

mod java;
mod storage;

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let done = app
        .internal_data_path()
        .ok_or("アプリのフォルダーがありません".to_string())
        .and_then(|dir| {
            let system = Arc::new(Java::new(app.clone()));
            let el = EventLoop::builder()
                .with_android_app(app)
                .build()
                .map_err(|e| e.to_string())?;
            softpal_player::run_library(el, dir, system)
        });
    if let Err(error) = done {
        eprintln!("{error}")
    }
    // The system may show the player again in this process, but an event loop can only be made once.
    std::process::exit(0)
}
