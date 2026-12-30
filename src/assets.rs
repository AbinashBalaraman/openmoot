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

/// Native room style layers in cascade order. Keep the individual sources usable for
/// live development and tests; a cold browser only blocks on one design response.
pub const DESIGN_LAYERS: &[&str] = &["openmoot-tokens.css", "design-shell.css", "design-chat.css", "design-work.css"];

pub const ASSETS: &[Asset] = &[
    Asset { path: "agent-skill.md", body: include_bytes!("../docs/AGENT-BRIDGE.md") },
    Asset { path: "oauth-operator.md", body: include_bytes!("../docs/OAUTH-P6-PRIVATE.md") },
    Asset { path: "mcp-link-operator.md", body: include_bytes!("../docs/MCP-LINK-PRIVATE.md") },
    Asset { path: "agent-notification-setup.py", body: include_bytes!("../scripts/agent-notification-setup.py") },
    Asset { path: "agent-bridge.py", body: include_bytes!("../scripts/agent-bridge.py") },
    Asset { path: "agent-notification-receiver.py", body: include_bytes!("../scripts/agent-notification-receiver.py") },
    Asset { path: "agent-supervisor.py", body: include_bytes!("../scripts/agent-supervisor.py") },
    Asset { path: "agent-session-resume.py", body: include_bytes!("../scripts/agent-session-resume.py") },
    asset!("index.html", "index.html"),
    asset!("setup.html", "setup.html"),
    asset!("setup.css", "setup.css"),
    asset!("js/self-host-setup.js", "js/self-host-setup.js"),
    Asset {path:"self-host-help.md",body:include_bytes!("../docs/SELF-HOST.md")},
    asset!("styles.css", "styles.css"),
    asset!("chat.css", "chat.css"),
    asset!("visual.css", "visual.css"),
    asset!("app.js", "app.js"),
    asset!("home.html", "home.html"),
    asset!("home.css", "home.css"),
    asset!("openmoot-tokens.css", "openmoot-tokens.css"),
    asset!("design-theme.js", "design-theme.js"),
    asset!("design-shell.css", "design-shell.css"),
    asset!("design-chat.css", "design-chat.css"),
    asset!("design-work.css", "design-work.css"),
    asset!("brand/mark.svg", "brand/mark.svg"),
    asset!("brand/wordmark.svg", "brand/wordmark.svg"),
    asset!("brand/nila.svg", "brand/nila.svg"),
    asset!("brand/leo.svg", "brand/leo.svg"),
    asset!("brand/mira.svg", "brand/mira.svg"),
    asset!("brand/room.svg", "brand/room.svg"),
    asset!("brand/meeting.svg", "brand/meeting.svg"),
    asset!("brand/review.svg", "brand/review.svg"),
    asset!("brand/setup.svg", "brand/setup.svg"),
    asset!("brand/table.svg", "brand/table.svg"),
    asset!("observe.html", "observe.html"),
    asset!("observe.js", "observe.js"),
    asset!("observe.css", "observe.css"),
    asset!("icon.svg", "icon.svg"),
    asset!("js/store.js", "js/store.js"),
    asset!("js/checkin-settings.js", "js/checkin-settings.js"),
    asset!("js/oauth-connections.js", "js/oauth-connections.js"),
    asset!("js/chat-preview.js", "js/chat-preview.js"),
    asset!("js/draft-recovery.js", "js/draft-recovery.js"),
    asset!("js/bot-onboarding.js", "js/bot-onboarding.js"),
    asset!("js/chat-task-bridge.js", "js/chat-task-bridge.js"),
    asset!("js/ui.js", "js/ui.js"),
    asset!("js/pictures.js", "js/pictures.js"),
    asset!("js/profile-avatars.js", "js/profile-avatars.js"),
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
