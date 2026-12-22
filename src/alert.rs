//! Getting your attention when a terminal you're not looking at finishes:
//! a sound you pick (or none) and the Dock icon bounce (only bounces while Velvet is in the background).

use std::{cell::Cell, path::Path, time::Instant};

use objc::{class, msg_send, runtime::Object, sel, sel_impl};

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

const TONES: &str = "/System/Library/PrivateFrameworks/ToneLibrary.framework/Versions/A/Resources/AlertTones";

/// Short, soft macOS sounds worth hearing fifty times a day: (name, file).
const ALL: [(&str, &str); 16] = [
    ("Glass", "/System/Library/Sounds/Glass.aiff"),
    ("Pop", "/System/Library/Sounds/Pop.aiff"),
    ("Purr", "/System/Library/Sounds/Purr.aiff"),
    ("Tink", "/System/Library/Sounds/Tink.aiff"),
    ("Bottle", "/System/Library/Sounds/Bottle.aiff"),
    ("Bamboo", "Modern/Bamboo.m4r"),
    ("Complete", "Modern/Complete.m4r"),
    ("Popcorn", "Modern/Popcorn.m4r"),
    ("Synth", "Modern/Synth.m4r"),
    ("Pulse", "Modern/Pulse.m4r"),
    ("Hello", "Modern/Hello.m4r"),
    ("Keys", "Modern/Keys.m4r"),
    ("Droplet", "EncoreInfinitum/Droplet-EncoreInfinitum.caf"),
    ("Cheers", "EncoreInfinitum/Cheers-EncoreInfinitum.caf"),
    ("Antic", "EncoreInfinitum/Antic-EncoreInfinitum.caf"),
    ("Slide", "EncoreInfinitum/Slide-EncoreInfinitum.caf"),
];

fn file(name: &str) -> Option<String> {
    let (_, f) = ALL.iter().find(|s| s.0 == name)?;
    let f = if f.starts_with('/') { f.to_string() } else { format!("{TONES}/{f}") };
    Path::new(&f).exists().then_some(f)
}

/// The sounds this Mac actually has, in menu order.
pub fn sounds() -> Vec<&'static str> {
    ALL.iter().map(|s| s.0).filter(|n| file(n).is_some()).collect()
}

/// Play a sound now (menu preview). "None" or an unknown name is silent.
pub fn play(name: &str) {
    if let Some(f) = file(name) {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .args(["-v", "0.6", &f])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

pub fn ring(sound: &str, bounce: bool) {
    // Several panes finishing together make one sound, not a chord.
    let quiet = LAST.with(|l| l.get().is_some_and(|t| t.elapsed().as_millis() < 1500));
    if quiet {
        return;
    }
    LAST.with(|l| l.set(Some(Instant::now())));
    play(sound);
    if bounce {
        unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            // NSInformationalRequest: one bounce, no nagging.
            let _: i64 = msg_send![app, requestUserAttention: 10i64];
        }
    }
}
