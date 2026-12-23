// Embedded web UI: the SPA ships inside the binary so a single executable needs
// no asset directory. Set OPENROOM_PUBLIC to serve a live directory instead.
pub struct Asset {
    pub path: &'static str,
    pub body: &'static [u8],
}

macro_rules! asset {
    ($path:expr, $file:expr) => {
        Asset {
            path: $path,
            body: include_bytes!(concat!("../public/", $file)),
        }
    };
}

pub const ASSETS: &[Asset] = &[
    asset!("index.html", "index.html"),
    asset!("styles.css", "styles.css"),
    asset!("chat.css", "chat.css"),
    asset!("app.js", "app.js"),
    asset!("observe.html", "observe.html"),
    asset!("observe.js", "observe.js"),
    asset!("observe.css", "observe.css"),
    asset!("icon.svg", "icon.svg"),
    asset!("js/store.js", "js/store.js"),
    asset!("js/chat-preview.js", "js/chat-preview.js"),
    asset!("js/ui.js", "js/ui.js"),
    asset!("js/meeting-clips.js", "js/meeting-clips.js"),
    asset!("js/room-packages.js", "js/room-packages.js"),
    asset!("js/views-core.js", "js/views-core.js"),
    asset!("js/views-modals.js", "js/views-modals.js"),
    asset!("js/views-pages.js", "js/views-pages.js"),
    asset!(
        "fonts/bricolage-grotesque-400800.woff2",
        "fonts/bricolage-grotesque-400800.woff2"
    ),
    asset!(
        "fonts/jetbrains-mono-400.woff2",
        "fonts/jetbrains-mono-400.woff2"
    ),
    asset!(
        "fonts/jetbrains-mono-600.woff2",
        "fonts/jetbrains-mono-600.woff2"
    ),
];

pub fn get(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|a| a.path == path)
}
