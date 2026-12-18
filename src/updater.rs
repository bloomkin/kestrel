use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSBundle, NSString};

use objc2_app_kit::NSAlert;
use rune::{App, MenuItem};

pub fn configure(app: App<crate::Kestrel>) -> App<crate::Kestrel> {
    let bundle = NSBundle::mainBundle();
    let configured = ["SUFeedURL", "SUPublicEDKey"].iter().all(|key| {
        bundle
            .objectForInfoDictionaryKey(&NSString::from_str(key))
            .and_then(|value| value.downcast::<NSString>().ok())
            .is_some_and(|value| !value.is_empty())
    });
    if !configured {
        return app;
    }

    // Start Sparkle on the AppKit thread after launch.
    app.handle().update(|_, _| CONTROLLER.with(|_| {}));
    app.menu_item(MenuItem::new("Check for Updates…", |_, _| check()))
}

thread_local! {
    static CONTROLLER: Option<Retained<AnyObject>> = load();
}

fn load() -> Option<Retained<AnyObject>> {
    let frameworks = NSBundle::mainBundle().privateFrameworksPath()?;
    let path = NSString::from_str(&format!("{frameworks}/Sparkle.framework"));
    let framework = NSBundle::bundleWithPath(&path)?;
    // SAFETY: Load the signed framework embedded in Kestrel's own bundle.
    if let Err(error) = unsafe { framework.loadAndReturnError() } {
        eprintln!("kestrel: could not load Sparkle: {error}");
        return None;
    }
    let class = AnyClass::get(c"SPUStandardUpdaterController")?;
    // SAFETY: Sparkle's standard controller starts automatically with both delegates nil.
    unsafe {
        let controller: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![controller, initWithUpdaterDelegate: None::<&AnyObject>, userDriverDelegate: None::<&AnyObject>]
    }
}

fn check() {
    CONTROLLER.with(|controller| {
        if let Some(controller) = controller {
            // SAFETY: AppKit menu action on the main thread with an optional sender.
            unsafe {
                let _: () = msg_send![&**controller, checkForUpdates: None::<&AnyObject>];
            }
        } else {
            let alert = NSAlert::new(objc2::MainThreadMarker::new().unwrap());
            alert.setMessageText(&NSString::from_str("Couldn’t check for updates"));
            alert.setInformativeText(&NSString::from_str("Sparkle could not start."));
            alert.runModal();
        }
    });
}
