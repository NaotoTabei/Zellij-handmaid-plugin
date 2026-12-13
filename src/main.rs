use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use zellij_tile::prelude::*;
use zellij_tile::shim::plugin_api::event::{
    ProtobufEvent, ProtobufEventPayload, ProtobufEventType,
};
use zellij_tile::shim::plugin_api::key::{
    ProtobufKey, ProtobufKeyModifier, ProtobufMainKey, ProtobufNamedKey,
};
use zellij_tile::shim::prost::Message;

const DEFAULT_SIDEBAR_WIDTH: usize = 24;
const SLIM_SIDEBAR_WIDTH: usize = 7;
const NARROW_SIDEBAR_WIDTH: usize = 12;
const MEDIUM_SIDEBAR_WIDTH: usize = 16;
const MIN_SIDEBAR_COLS: usize = 6;
const MIN_EXPANDED_COLS: usize = 17;
const MAX_SIDEBAR_COLS: usize = 80;
const MIN_SIDEBAR_PERCENT: usize = 5;
const MAX_SIDEBAR_PERCENT: usize = 50;
const BASE_SIDEBAR_PERCENT: usize = 8;
const RESIZE_STEP_PERCENT: usize = 5;
const MIN_NATIVE_SHRINK_PERCENT: usize = 10;
const CWD_POLL_INTERVAL_SECS: f64 = 2.0;
const MAX_PENDING_SYNC_STALE_RENDERS: u8 = 12;
const MAX_DRIFT_SYNC_ATTEMPTS: u8 = 2;

const DEFAULT_PLUGIN_LOCATION: &str =
    "file:~/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm";
const DEFAULT_ELLIPSIS: &str = "…";
const DEFAULT_STATE_LAYOUT_NAME: &str = "vertical-tabs-state";
const MAX_SAVED_TABS: usize = 64;
const MAX_PENDING_LAUNCHES: usize = 16;
const POWERSHELL_CWD_SYNC_MARKER: &str = "$__zvt_p=";
const POWERSHELL_CWD_SYNC_SCRIPT: &str = "$__zvt_p=(Get-Command prompt -ErrorAction SilentlyContinue).ScriptBlock; function global:prompt { try { [Environment]::CurrentDirectory = (Get-Location -PSProvider FileSystem).ProviderPath } catch {}; if ($__zvt_p) { & $__zvt_p } else { 'PS ' + $PWD + '> ' } }";

// ANSI color palette (256-color, readable on both dark and light terminals)
const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";

const FG_BORDER: &str = "\x1b[38;5;240m";
const FG_MUTED: &str = "\x1b[38;5;245m";
const FG_TEXT: &str = "\x1b[38;5;252m";
const FG_BRIGHT: &str = "\x1b[38;5;255m";
const FG_ACCENT: &str = "\x1b[38;5;81m";
const FG_BELL: &str = "\x1b[38;5;214m";

const BG_HEADER: &str = "\x1b[48;5;235m";
const BG_BTN: &str = "\x1b[48;5;238m";
const BG_BTN_ACTIVE: &str = "\x1b[48;5;24m";
const BG_MENU: &str = "\x1b[48;5;236m";
const BG_MENU_HOVER: &str = "\x1b[48;5;25m";
const BG_TAB_ACTIVE: &str = "\x1b[48;5;24m";
const BG_TAB_HOVER: &str = "\x1b[48;5;236m";
const BG_CLOSE_HOVER: &str = "\x1b[48;5;160m";
const BG_OVERFLOW: &str = "\x1b[48;5;235m";
const BG_RENAME: &str = "\x1b[48;5;23m";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Profile {
    name: String,
    command: String,
    args: Vec<String>,
}

impl Profile {
    fn new(name: impl Into<String>, command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            args,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum WheelMode {
    /// Scroll the tab list when overflowing, otherwise switch tabs.
    #[default]
    Auto,
    /// Always scroll the tab list when possible.
    Scroll,
    /// Always switch to previous/next tab on wheel scroll.
    Switch,
}

impl WheelMode {
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "scroll" => Self::Scroll,
            "switch" => Self::Switch,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum NewTabCwdMode {
    /// Open new profile tabs in each shell's default home directory (~ / wsl --cd ~).
    #[default]
    Home,
    /// Inherit the currently focused pane's working directory (Zellij default).
    Inherit,
    /// Open new profile tabs in a fixed custom directory path.
    Fixed(String),
}

impl NewTabCwdMode {
    fn parse(value: &str) -> Self {
        let trimmed = value.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" | "home" | "default" | "~" => Self::Home,
            "inherit" | "current" | "active" => Self::Inherit,
            _ => {
                let normalized = normalize_cwd_path(trimmed);
                if normalized.is_empty() {
                    Self::Home
                } else {
                    Self::Fixed(normalized)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotRole {
    Main,
    Medium,
    Narrow,
    Slim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SidebarTier {
    #[default]
    Main,
    Medium,
    Narrow,
}

impl SidebarTier {
    fn as_role(self) -> SlotRole {
        match self {
            Self::Main => SlotRole::Main,
            Self::Medium => SlotRole::Medium,
            Self::Narrow => SlotRole::Narrow,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Medium => "medium",
            Self::Narrow => "narrow",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "main" => Some(Self::Main),
            "medium" => Some(Self::Medium),
            "narrow" => Some(Self::Narrow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenameState {
    slot_id: SlotId,
    tab_id: u64,
    tab_position: usize,
    buffer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingSync {
    target_steps: usize,
    from_cols: usize,
    last_seen_cols: usize,
    screen_cols: usize,
    stale_renders: u8,
}

#[derive(Debug, Clone)]
struct SlotState {
    role: SlotRole,
    rows: usize,
    cols: usize,
    base_percent: usize,
    current_steps: usize,
    hover: Option<(usize, usize)>,
    observed_step_cols: Option<usize>,
    initial_width_fitted: bool,
    synced_width_epoch: u64,
    pending_sync: Option<PendingSync>,
    settled_sync: Option<(usize, usize)>,
    drift_attempts: u8,
    cursor_visible: bool,
}

impl SlotState {
    fn new(role: SlotRole) -> Self {
        Self::new_with_base(role, BASE_SIDEBAR_PERCENT)
    }

    fn new_with_base(role: SlotRole, base_percent: usize) -> Self {
        let snapped_steps = snap_percent_to_steps(base_percent);
        let normalized_base = steps_to_percent(snapped_steps);
        Self {
            role,
            rows: 24,
            cols: match role {
                SlotRole::Slim => SLIM_SIDEBAR_WIDTH,
                SlotRole::Narrow => NARROW_SIDEBAR_WIDTH,
                SlotRole::Medium => MEDIUM_SIDEBAR_WIDTH,
                SlotRole::Main => DEFAULT_SIDEBAR_WIDTH,
            },
            base_percent: normalized_base,
            current_steps: snapped_steps,
            hover: None,
            observed_step_cols: None,
            initial_width_fitted: false,
            synced_width_epoch: 0,
            pending_sync: None,
            settled_sync: None,
            drift_attempts: 0,
            cursor_visible: false,
        }
    }

    fn reset_sync_tracking(&mut self) {
        self.pending_sync = None;
        self.settled_sync = None;
        self.drift_attempts = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ControlBarLayout {
    toggle_start: usize,
    toggle_end: usize,
    shrink_start: usize,
    shrink_end: usize,
    grow_start: usize,
    grow_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SavedTab {
    name: String,
    command: String,
    args: Vec<String>,
    cwd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PersistedState {
    width_cols: Option<usize>,
    width_percent: Option<usize>,
    width_tier: Option<SidebarTier>,
    collapsed: Option<bool>,
    tabs: Vec<SavedTab>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveTabMeta {
    command: String,
    args: Vec<String>,
    cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingLaunch {
    tab_id: Option<usize>,
    name: String,
    meta: LiveTabMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListEntry {
    LiveTab(usize),
    DormantHeader { count: usize },
    DormantTab(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKind {
    ControlBar(ControlBarLayout),
    ActionBar {
        dropdown_start_col: usize,
        dropdown_end_col: usize,
    },
    ProfileItem {
        profile_idx: usize,
    },
    Separator,
    OverflowUp {
        hidden: usize,
    },
    TabItem {
        tab_idx: usize,
        close_start_col: usize,
        close_end_col: usize,
    },
    DormantHeader {
        count: usize,
    },
    DormantTabItem {
        dormant_idx: usize,
        close_start_col: usize,
        close_end_col: usize,
    },
    OverflowDown {
        hidden: usize,
    },
    Hint,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderPlan {
    rows: Vec<RowKind>,
    list_rows: usize,
    visible_tab_count: usize,
    is_overflowing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TabDragState {
    role: SlotRole,
    source_tab_id: usize,
    source_position: usize,
    target_position: usize,
    dragged: bool,
    pending_switch_tab_position: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TabWindow {
    scroll_offset: usize,
    visible_count: usize,
    hidden_above: usize,
    hidden_below: usize,
}

#[derive(Default)]
struct VerticalTabsPlugin {
    tabs: Vec<TabInfo>,
    profiles: Vec<Profile>,
    default_profile_idx: usize,
    sidebar_width: usize,
    sidebar_tier: SidebarTier,
    collapsed: bool,
    plugin_location: Option<String>,
    raw_config: BTreeMap<String, String>,
    config_loaded: bool,
    wheel_mode: WheelMode,
    new_tab_cwd: NewTabCwdMode,
    ellipsis: String,

    slots: BTreeMap<SlotId, SlotState>,
    dropdown_open: bool,
    scroll_offset: usize,

    shared_main_cols: Option<usize>,
    shared_main_percent: Option<usize>,
    shared_main_screen_cols: Option<usize>,
    shared_resize_steps: Option<usize>,
    last_known_screen_cols: Option<usize>,
    width_sync_epoch: u64,
    pending_master_resize_slot: Option<SlotId>,
    slot_to_tab_id: BTreeMap<SlotId, usize>,
    tab_display_cols: BTreeMap<usize, usize>,
    #[cfg(test)]
    test_resize_log: Vec<(SlotId, Resize)>,
    permissions_granted: bool,
    last_active_tab_id: Option<usize>,
    renaming: Option<RenameState>,
    tab_order: Vec<usize>,
    tab_drag: Option<TabDragState>,

    // Dormant tab persistence (Way B-2: browser-style suspended tabs, click to wake)
    persist_disabled: bool,
    state_layout_name: String,
    state_loaded: bool,
    pane_manifest_seen: bool,
    last_pane_manifest: Option<PaneManifest>,
    last_saved_kdl: String,
    dormant_tabs: Vec<SavedTab>,
    live_tab_meta: BTreeMap<usize, LiveTabMeta>,
    pane_to_tab: BTreeMap<u32, usize>,
    tab_primary_pane: BTreeMap<usize, u32>,
    pane_cwds: BTreeMap<u32, String>,
    pending_launches: Vec<PendingLaunch>,
    cwd_timer_armed: bool,
    state_dirty: bool,
}

// Custom shared plugin exports equivalent to `register_shared_plugin!(VerticalTabsPlugin)`,
// with Unicode-preserving decoding for `Key` / `InterceptedKeyPress` events to work around
// zellij-utils 0.46.1 truncating non-ASCII key characters via `char_index as u8 as char`.
thread_local! {
    static STATE: std::cell::RefCell<VerticalTabsPlugin> =
        std::cell::RefCell::new(Default::default());
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        zellij_tile::shim::report_panic(info);
    }));
}

#[no_mangle]
pub fn zellij_shared_plugin() {}

#[no_mangle]
fn load() {
    STATE.with(|state| {
        use std::convert::TryFrom;
        use zellij_tile::shim::plugin_api::action::ProtobufPluginConfiguration;
        let protobuf_bytes: Vec<u8> = zellij_tile::shim::protobuf_bytes_from_stdin().unwrap();
        let protobuf_configuration: ProtobufPluginConfiguration =
            ProtobufPluginConfiguration::decode(protobuf_bytes.as_slice()).unwrap();
        let plugin_configuration: BTreeMap<String, String> =
            BTreeMap::try_from(&protobuf_configuration).unwrap();
        <VerticalTabsPlugin as ZellijSharedPlugin>::load(
            &mut *state.borrow_mut(),
            plugin_configuration,
        );
    });
}

#[no_mangle]
pub fn shared_update() -> i32 {
    let context = zellij_tile::read_shared_context();
    let event = {
        let protobuf_bytes: Vec<u8> = zellij_tile::shim::protobuf_bytes_from_stdin().unwrap();
        match decode_event_preserving_unicode(&protobuf_bytes) {
            Ok(event) => event,
            Err(e) => {
                eprintln!("Skipping an event this plugin cannot read: {}", e);
                return zellij_tile::write_render_request(Default::default());
            }
        }
    };
    let render = STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::update(&mut *state.borrow_mut(), event, context)
    });
    zellij_tile::write_render_request(render)
}

#[no_mangle]
pub fn shared_pipe() -> i32 {
    let context = zellij_tile::read_shared_context();
    let protobuf_bytes: Vec<u8> = zellij_tile::shim::protobuf_bytes_from_stdin().unwrap();
    let Some(pipe_message) =
        zellij_tile::shim::plugin_api::pipe_message::pipe_message_from_protobuf_bytes(
            &protobuf_bytes,
        )
    else {
        return zellij_tile::write_render_request(Default::default());
    };
    let render = STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::pipe(
            &mut *state.borrow_mut(),
            pipe_message,
            context,
        )
    });
    zellij_tile::write_render_request(render)
}

#[no_mangle]
pub fn shared_render(rows: i32, cols: i32, slot_id: i32, client_id: i32) {
    STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::render(
            &mut *state.borrow_mut(),
            rows as usize,
            cols as usize,
            slot_id as u32,
            client_id as u32,
        );
    });
}

#[no_mangle]
pub fn slot_added() {
    let slot = zellij_tile::read_shared_slot();
    STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::slot_added(&mut *state.borrow_mut(), slot);
    });
}

#[no_mangle]
pub fn slot_removed(slot_id: i32) {
    STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::slot_removed(
            &mut *state.borrow_mut(),
            slot_id as u32,
        );
    });
}

#[no_mangle]
pub fn client_connected(client_id: i32) {
    STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::client_connected(
            &mut *state.borrow_mut(),
            client_id as u32,
        );
    });
}

#[no_mangle]
pub fn client_disconnected(client_id: i32) {
    STATE.with(|state| {
        <VerticalTabsPlugin as ZellijSharedPlugin>::client_disconnected(
            &mut *state.borrow_mut(),
            client_id as u32,
        );
    });
}

#[no_mangle]
pub fn plugin_version() {
    println!("{}", VERSION);
}

#[no_mangle]
pub fn zellij_plugin_contract() {}

fn decode_event_preserving_unicode(bytes: &[u8]) -> Result<Event, &'static str> {
    if let Ok(pb_event) = ProtobufEvent::decode(bytes) {
        match ProtobufEventType::try_from(pb_event.name).ok() {
            Some(ProtobufEventType::Key) => {
                return match pb_event.payload {
                    Some(ProtobufEventPayload::KeyPayload(pb_key)) => {
                        Ok(Event::Key(decode_key_preserving_unicode(pb_key)?))
                    }
                    _ => Err("Malformed payload for the Key Event"),
                };
            }
            Some(ProtobufEventType::InterceptedKeyPress) => {
                return match pb_event.payload {
                    Some(ProtobufEventPayload::KeyPayload(pb_key)) => Ok(
                        Event::InterceptedKeyPress(decode_key_preserving_unicode(pb_key)?),
                    ),
                    _ => Err("Malformed payload for the InterceptedKeyPress Event"),
                };
            }
            _ => {}
        }
    }
    zellij_tile::shim::plugin_api::event::event_from_protobuf_bytes(bytes)
}

fn decode_key_preserving_unicode(
    protobuf_key: ProtobufKey,
) -> Result<KeyWithModifier, &'static str> {
    let bare_key = match protobuf_key.main_key.ok_or("Key must have main_key")? {
        ProtobufMainKey::Char(code_point) => {
            let ch = u32::try_from(code_point)
                .ok()
                .and_then(char::from_u32)
                .ok_or("invalid_unicode_char")?;
            BareKey::Char(ch)
        }
        ProtobufMainKey::Key(key_index) => {
            let named = ProtobufNamedKey::try_from(key_index)
                .ok()
                .ok_or("invalid_key")?;
            named_key_to_bare_key(named)
        }
    };

    let mut key_modifiers = BTreeSet::new();
    if let Some(main_modifier) = protobuf_key.modifier {
        key_modifiers.insert(decode_key_modifier(main_modifier)?);
    }
    for key_modifier in protobuf_key.additional_modifiers {
        key_modifiers.insert(decode_key_modifier(key_modifier)?);
    }

    Ok(KeyWithModifier {
        bare_key,
        key_modifiers,
    })
}

fn decode_key_modifier(raw: i32) -> Result<KeyModifier, &'static str> {
    match ProtobufKeyModifier::try_from(raw)
        .ok()
        .ok_or("invalid key modifier")?
    {
        ProtobufKeyModifier::Ctrl => Ok(KeyModifier::Ctrl),
        ProtobufKeyModifier::Alt => Ok(KeyModifier::Alt),
        ProtobufKeyModifier::Shift => Ok(KeyModifier::Shift),
        ProtobufKeyModifier::Super => Ok(KeyModifier::Super),
    }
}

fn named_key_to_bare_key(named_key: ProtobufNamedKey) -> BareKey {
    match named_key {
        ProtobufNamedKey::PageDown => BareKey::PageDown,
        ProtobufNamedKey::PageUp => BareKey::PageUp,
        ProtobufNamedKey::LeftArrow => BareKey::Left,
        ProtobufNamedKey::DownArrow => BareKey::Down,
        ProtobufNamedKey::UpArrow => BareKey::Up,
        ProtobufNamedKey::RightArrow => BareKey::Right,
        ProtobufNamedKey::Home => BareKey::Home,
        ProtobufNamedKey::End => BareKey::End,
        ProtobufNamedKey::Backspace => BareKey::Backspace,
        ProtobufNamedKey::Delete => BareKey::Delete,
        ProtobufNamedKey::Insert => BareKey::Insert,
        ProtobufNamedKey::F1 => BareKey::F(1),
        ProtobufNamedKey::F2 => BareKey::F(2),
        ProtobufNamedKey::F3 => BareKey::F(3),
        ProtobufNamedKey::F4 => BareKey::F(4),
        ProtobufNamedKey::F5 => BareKey::F(5),
        ProtobufNamedKey::F6 => BareKey::F(6),
        ProtobufNamedKey::F7 => BareKey::F(7),
        ProtobufNamedKey::F8 => BareKey::F(8),
        ProtobufNamedKey::F9 => BareKey::F(9),
        ProtobufNamedKey::F10 => BareKey::F(10),
        ProtobufNamedKey::F11 => BareKey::F(11),
        ProtobufNamedKey::F12 => BareKey::F(12),
        ProtobufNamedKey::Tab => BareKey::Tab,
        ProtobufNamedKey::Esc => BareKey::Esc,
        ProtobufNamedKey::CapsLock => BareKey::CapsLock,
        ProtobufNamedKey::ScrollLock => BareKey::ScrollLock,
        ProtobufNamedKey::PrintScreen => BareKey::PrintScreen,
        ProtobufNamedKey::Pause => BareKey::Pause,
        ProtobufNamedKey::Menu => BareKey::Menu,
        ProtobufNamedKey::NumLock => BareKey::NumLock,
        ProtobufNamedKey::Enter => BareKey::Enter,
    }
}

impl VerticalTabsPlugin {
    fn ensure_initialized(&mut self) {
        if self.profiles.is_empty() {
            self.profiles = default_profiles();
        }
        if self.sidebar_width == 0 {
            self.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
        }
        if self.ellipsis.is_empty() {
            self.ellipsis = DEFAULT_ELLIPSIS.to_string();
        }
        if self.state_layout_name.is_empty() {
            self.state_layout_name = DEFAULT_STATE_LAYOUT_NAME.to_string();
        }
        if self.default_profile_idx >= self.profiles.len() {
            self.default_profile_idx = 0;
        }
    }

    fn apply_configuration(&mut self, configuration: BTreeMap<String, String>) {
        self.raw_config = configuration.clone();
        self.config_loaded = true;
        self.profiles = parse_profiles(&configuration);

        if self.shared_main_cols.is_none() {
            self.sidebar_width = configuration
                .get("sidebar_width")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|&w| w >= MIN_SIDEBAR_COLS)
                .unwrap_or(DEFAULT_SIDEBAR_WIDTH);
        }

        self.wheel_mode = configuration
            .get("wheel_mode")
            .map(|v| WheelMode::parse(v))
            .unwrap_or_default();

        self.new_tab_cwd = configuration
            .get("new_tab_cwd")
            .map(|v| NewTabCwdMode::parse(v))
            .unwrap_or_default();

        self.ellipsis = configuration
            .get("ellipsis")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_ELLIPSIS.to_string());

        if let Some(raw_persist) = configuration.get("persist_tabs") {
            let lowered = raw_persist.trim().to_ascii_lowercase();
            self.persist_disabled = matches!(lowered.as_str(), "false" | "0" | "off" | "no");
        }

        if let Some(layout_name) = configuration
            .get("state_layout")
            .and_then(|v| sanitize_layout_name(v))
        {
            self.state_layout_name = layout_name;
        } else if self.state_layout_name.is_empty() {
            self.state_layout_name = DEFAULT_STATE_LAYOUT_NAME.to_string();
        }

        if let Some(loc) = configuration
            .get("plugin_location")
            .map(|v| normalize_plugin_location(v))
            .filter(|v| !v.is_empty())
        {
            if is_concrete_plugin_location(&loc) || self.plugin_location.is_none() {
                self.plugin_location = Some(loc);
            }
        }

        self.default_profile_idx = resolve_default_profile_index(
            configuration.get("default_profile").map(|s| s.as_str()),
            &self.profiles,
        );
    }

    fn has_concrete_plugin_location(&self) -> bool {
        self.plugin_location
            .as_deref()
            .is_some_and(is_concrete_plugin_location)
    }

    fn resolved_plugin_location(&self) -> String {
        self.plugin_location
            .clone()
            .unwrap_or_else(|| DEFAULT_PLUGIN_LOCATION.to_string())
    }

    fn discover_self_location_if_needed(&mut self) {
        if self.has_concrete_plugin_location() || !self.permissions_granted {
            return;
        }
        for &slot_id in self.slots.keys() {
            if let Some(pane_info) = host_get_pane_info(PaneId::Plugin(slot_id)) {
                if let Some(loc) = extract_plugin_location_from_pane_info(&pane_info) {
                    self.plugin_location = Some(loc);
                    return;
                }
            }
        }
    }

    fn active_visible_role(&self) -> SlotRole {
        if self.collapsed {
            SlotRole::Slim
        } else {
            self.sidebar_tier.as_role()
        }
    }

    fn has_role_peer(&self, role: SlotRole) -> bool {
        self.slots.values().any(|s| s.role == role)
    }

    fn active_slot_id_for_role(&self, role: SlotRole) -> Option<SlotId> {
        if let Some(active_tab_id) = self.active_tab().map(|t| t.tab_id) {
            if let Some(slot_id) = self.slots.iter().find_map(|(&id, s)| {
                (s.role == role && self.slot_to_tab_id.get(&id) == Some(&active_tab_id))
                    .then_some(id)
            }) {
                return Some(slot_id);
            }
        }
        self.slots
            .iter()
            .find(|(_, s)| s.role == role)
            .map(|(&id, _)| id)
    }

    fn active_visible_slot_id(&self) -> Option<SlotId> {
        self.active_slot_id_for_role(self.active_visible_role())
            .or_else(|| self.active_main_slot_id())
    }

    fn sync_slot_collapsed(&self, slot_id: SlotId) {
        let Some(slot) = self.slots.get(&slot_id) else {
            return;
        };
        let should_collapse = slot.role != self.active_visible_role();
        host_set_collapsed_slot(slot_id, should_collapse);
    }

    fn sync_all_slots_collapsed(&self) {
        // Hide all outgoing roles FIRST, then reveal the incoming role (prioritizing the active
        // tab's slots first so the visible sidebar updates before background tabs). Hiding the
        // outgoing slot before revealing the incoming slot prevents Zellij from recalculating and
        // resetting the newly revealed slot's width back to 8% when the outgoing slot collapses.
        let active_tab_id = self.active_tab().map(|t| t.tab_id);
        let visible_role = self.active_visible_role();
        let mut hide_active = Vec::new();
        let mut hide_other = Vec::new();
        let mut show_active = Vec::new();
        let mut show_other = Vec::new();

        for (&slot_id, slot) in &self.slots {
            let is_active = active_tab_id
                .is_some_and(|tid| self.slot_to_tab_id.get(&slot_id) == Some(&tid));
            let should_hide = slot.role != visible_role;
            if should_hide {
                if is_active {
                    hide_active.push(slot_id);
                } else {
                    hide_other.push(slot_id);
                }
            } else if is_active {
                show_active.push(slot_id);
            } else {
                show_other.push(slot_id);
            }
        }

        for id in hide_active {
            host_set_collapsed_slot(id, true);
        }
        for id in show_active {
            host_set_collapsed_slot(id, false);
        }
        for id in hide_other {
            host_set_collapsed_slot(id, true);
        }
        for id in show_other {
            host_set_collapsed_slot(id, false);
        }
    }

    fn sync_all_slots_unselectable(&self) {
        let rename_slot = self.renaming.as_ref().map(|r| r.slot_id);
        for &slot_id in self.slots.keys() {
            if Some(slot_id) != rename_slot {
                host_set_selectable_slot(slot_id, false);
            }
        }
    }

    fn pending_stale_limit(&self) -> u8 {
        self.tabs
            .len()
            .saturating_mul(3)
            .max(MAX_PENDING_SYNC_STALE_RENDERS as usize)
            .min(60) as u8
    }

    fn reveal_main_tier_with_steps(&mut self, target_steps: usize) {
        self.shared_resize_steps = Some(target_steps);
        self.shared_main_percent = Some(steps_to_percent(target_steps));
        self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
        let has_screen = self.has_known_screen_cols();
        let screen_cols = if has_screen { self.screen_cols() } else { 0 };
        if has_screen {
            let expected_cols = percent_to_cols(steps_to_percent(target_steps), screen_cols);
            self.record_shared_main_width(expected_cols);
        }
        let active_tab_id = self.active_tab().map(|t| t.tab_id);
        let active_main = self.active_main_slot_id();

        // 1. Hide all non-Main slots on the ACTIVE tab FIRST, then show and resize the active Main
        //    slot in one burst so the visible sidebar snaps directly to target width without gap.
        let active_non_mains: Vec<SlotId> = self
            .slots
            .iter()
            .filter(|(&id, s)| {
                s.role != SlotRole::Main
                    && active_tab_id
                        .is_some_and(|tid| self.slot_to_tab_id.get(&id) == Some(&tid))
            })
            .map(|(&id, _)| id)
            .collect();
        for id in active_non_mains {
            host_set_collapsed_slot(id, true);
        }
        if let Some(main_id) = active_main {
            host_set_collapsed_slot(main_id, false);
            self.expand_main_slot_to_target(main_id, target_steps, has_screen, screen_cols);
        }

        // 2. Now update all remaining background tabs
        let other_non_mains: Vec<SlotId> = self
            .slots
            .iter()
            .filter(|(&id, s)| {
                s.role != SlotRole::Main
                    && !active_tab_id
                        .is_some_and(|tid| self.slot_to_tab_id.get(&id) == Some(&tid))
            })
            .map(|(&id, _)| id)
            .collect();
        let other_mains: Vec<SlotId> = self
            .slots
            .iter()
            .filter(|(&id, s)| s.role == SlotRole::Main && Some(id) != active_main)
            .map(|(&id, _)| id)
            .collect();
        for id in other_non_mains {
            host_set_collapsed_slot(id, true);
        }
        for id in other_mains {
            host_set_collapsed_slot(id, false);
            self.expand_main_slot_to_target(id, target_steps, has_screen, screen_cols);
        }
    }

    fn switch_to_tier(&mut self, next_tier: SidebarTier, restore_saved_main_steps: bool) {
        if self.renaming.is_some() {
            self.finish_rename(false);
        }
        self.sidebar_tier = next_tier;
        self.collapsed = false;
        self.dropdown_open = false;
        self.pending_master_resize_slot = None;
        for slot in self.slots.values_mut() {
            slot.hover = None;
        }
        if next_tier == SidebarTier::Main {
            let target_steps = if restore_saved_main_steps {
                self.target_expanded_steps()
            } else if self.has_known_screen_cols() {
                min_usable_steps_for_screen(self.screen_cols())
            } else {
                0
            };
            self.reveal_main_tier_with_steps(target_steps);
        } else {
            self.sync_all_slots_collapsed();
        }
        if self.permissions_granted {
            move_focus(Direction::Right);
        }
        self.state_dirty = true;
    }

    fn set_collapsed(&mut self, collapsed: bool) {
        if self.renaming.is_some() {
            self.finish_rename(false);
        }
        self.collapsed = collapsed;
        self.dropdown_open = false;
        self.pending_master_resize_slot = None;
        for slot in self.slots.values_mut() {
            slot.hover = None;
        }
        if !collapsed && self.sidebar_tier == SidebarTier::Main {
            let target_steps = self.target_expanded_steps();
            self.reveal_main_tier_with_steps(target_steps);
        } else {
            self.sync_all_slots_collapsed();
        }
        if self.permissions_granted {
            move_focus(Direction::Right);
        }
        // Mark state dirty and flush asynchronously on the periodic timer / BeforeClose so
        // synchronous disk save_layout I/O never stalls collapse/expand responsiveness.
        self.state_dirty = true;
    }

    fn expand_main_slot_to_target(
        &mut self,
        id: SlotId,
        target_steps: usize,
        has_screen: bool,
        screen_cols: usize,
    ) {
        let expected_base_cols = if let Some(slot) = self.slots.get_mut(&id) {
            slot.reset_sync_tracking();
            slot.current_steps = snap_percent_to_steps(slot.base_percent);
            slot.synced_width_epoch = 0;
            if has_screen {
                let base_cols = percent_to_cols(slot.base_percent, screen_cols);
                slot.cols = base_cols;
                base_cols
            } else {
                slot.cols
            }
        } else {
            0
        };
        if self.is_slot_at_current_screen(id) {
            self.sync_slot_to_steps(id, target_steps, None);
            if let Some(slot) = self.slots.get_mut(&id) {
                if let Some(ref mut pending) = slot.pending_sync {
                    pending.from_cols = expected_base_cols;
                    pending.last_seen_cols = expected_base_cols;
                }
            }
        }
    }

    fn active_tab(&self) -> Option<&TabInfo> {
        self.tabs.iter().find(|t| t.active)
    }

    fn active_tab_index(&self) -> Option<usize> {
        self.tabs.iter().position(|t| t.active)
    }

    fn screen_cols(&self) -> usize {
        self.active_tab()
            .map(|t| t.display_area_columns)
            .filter(|&c| c > 0)
            .unwrap_or(160)
    }

    fn has_known_screen_cols(&self) -> bool {
        self.active_tab()
            .is_some_and(|t| t.display_area_columns > 0)
    }

    fn max_allowed_width(&self) -> usize {
        let half = (self.screen_cols() / 2).max(DEFAULT_SIDEBAR_WIDTH);
        half.min(MAX_SIDEBAR_COLS)
    }

    fn active_main_width(&self) -> usize {
        if let Some(target) = self.desired_main_cols_for_screen() {
            return target;
        }
        self.slots
            .values()
            .filter(|s| s.role == SlotRole::Main && s.cols > 0)
            .map(|s| s.cols)
            .max()
            .unwrap_or(self.sidebar_width.max(DEFAULT_SIDEBAR_WIDTH))
    }

    fn has_slim_peer(&self) -> bool {
        self.slots.values().any(|s| s.role == SlotRole::Slim)
    }

    fn live_slot_cols(&self, slot_id: SlotId) -> usize {
        if self.permissions_granted {
            if let Some(info) = host_get_pane_info(PaneId::Plugin(slot_id)) {
                if info.pane_columns > 0 {
                    return info.pane_columns;
                }
            }
        }
        self.slots.get(&slot_id).map(|s| s.cols).unwrap_or(0)
    }

    fn observed_or_estimated_step(&self, slot_id: SlotId) -> usize {
        self.slots
            .get(&slot_id)
            .and_then(|s| s.observed_step_cols)
            .or_else(|| {
                self.slots
                    .values()
                    .filter(|s| s.role == SlotRole::Main)
                    .find_map(|s| s.observed_step_cols)
            })
            .unwrap_or_else(|| estimate_resize_step(self.screen_cols()))
            .max(1)
    }

    fn current_resize_steps(&self) -> usize {
        if let Some(steps) = self.shared_resize_steps {
            return steps;
        }
        if let Some(pct) = self.shared_main_percent {
            return snap_percent_to_steps(pct);
        }
        if self.has_known_screen_cols() {
            let screen_cols = self.screen_cols();
            let desired = self.sidebar_width.max(MIN_EXPANDED_COLS);
            let min_usable = min_usable_steps_for_screen(screen_cols);
            let max_steps = max_steps_for_screen(screen_cols);
            return snap_percent_to_steps(width_to_percent(desired, screen_cols))
                .clamp(min_usable, max_steps);
        }
        0
    }

    fn target_expanded_steps(&self) -> usize {
        let base = self.current_resize_steps();
        if self.has_known_screen_cols() {
            let screen_cols = self.screen_cols();
            let min_usable = min_usable_steps_for_screen(screen_cols);
            let max_steps = max_steps_for_screen(screen_cols);
            base.clamp(min_usable, max_steps)
        } else {
            base
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn effective_sidebar_percent(&self) -> usize {
        steps_to_percent(self.target_expanded_steps())
    }

    fn active_main_slot_id(&self) -> Option<SlotId> {
        if let Some(active_tab_id) = self.active_tab().map(|t| t.tab_id) {
            if let Some(slot_id) = self.slots.iter().find_map(|(&id, s)| {
                (s.role == SlotRole::Main
                    && self.slot_to_tab_id.get(&id) == Some(&active_tab_id))
                .then_some(id)
            }) {
                return Some(slot_id);
            }
        }
        self.slots
            .iter()
            .find(|(_, s)| s.role == SlotRole::Main)
            .map(|(&id, _)| id)
    }

    fn is_slot_on_active_tab(&self, slot_id: SlotId) -> bool {
        if self.tabs.len() <= 1 {
            return true;
        }
        let Some(active_tab_id) = self.active_tab().map(|t| t.tab_id) else {
            return true;
        };
        if let Some(&tab_id) = self.slot_to_tab_id.get(&slot_id) {
            return tab_id == active_tab_id;
        }
        // Fallback for a brand-new Main slot (e.g. spawned while collapsed) before its first
        // PaneUpdate registers `slot_to_tab_id`: if no other Main slot owns the active tab yet,
        // treat this newly rendered Main slot as belonging to the active tab.
        let active_tab_already_has_main = self.slots.iter().any(|(&id, s)| {
            s.role == SlotRole::Main && self.slot_to_tab_id.get(&id) == Some(&active_tab_id)
        });
        !active_tab_already_has_main
    }

    fn is_slot_at_current_screen(&self, slot_id: SlotId) -> bool {
        if !self.has_known_screen_cols() {
            return true;
        }
        if self.is_slot_on_active_tab(slot_id) {
            return true;
        }
        let current_screen = self.screen_cols();
        self.slot_to_tab_id
            .get(&slot_id)
            .and_then(|tab_id| self.tab_display_cols.get(tab_id))
            .is_none_or(|&tab_cols| tab_cols == 0 || tab_cols.abs_diff(current_screen) <= 1)
    }

    fn sync_slot_to_steps(
        &mut self,
        slot_id: SlotId,
        target_steps: usize,
        observed_cols: Option<usize>,
    ) {
        let has_screen = self.has_known_screen_cols();
        let screen_cols = if has_screen { self.screen_cols() } else { 0 };
        let at_current_screen = self.is_slot_at_current_screen(slot_id);

        let (current_steps, from_cols) = {
            let Some(slot) = self.slots.get_mut(&slot_id) else {
                return;
            };
            if slot.role != SlotRole::Main {
                return;
            }
            if let Some(obs_cols) = observed_cols.filter(|&c| c > 0) {
                if has_screen && at_current_screen && slot.pending_sync.is_none() {
                    slot.current_steps = nearest_steps_for_cols(obs_cols, screen_cols);
                }
            }
            let from_cols = observed_cols.filter(|&c| c > 0).unwrap_or(slot.cols);
            (slot.current_steps, from_cols)
        };

        let mut sent = false;
        if target_steps > current_steps {
            for _ in 0..(target_steps - current_steps) {
                self.send_resize_step(slot_id, Resize::Increase);
                sent = true;
            }
        } else if current_steps > target_steps {
            for _ in 0..(current_steps - target_steps) {
                self.send_resize_step(slot_id, Resize::Decrease);
                sent = true;
            }
        }

        let epoch = self.width_sync_epoch;
        if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.current_steps = target_steps;
            slot.synced_width_epoch = epoch;
            slot.initial_width_fitted = true;
            if sent {
                slot.pending_sync = Some(PendingSync {
                    target_steps,
                    from_cols,
                    last_seen_cols: from_cols,
                    screen_cols,
                    stale_renders: 0,
                });
                slot.settled_sync = None;
            }
        }
    }

    fn desired_main_cols_for_screen(&self) -> Option<usize> {
        if self.shared_resize_steps.is_some() || self.shared_main_percent.is_some() {
            let pct = steps_to_percent(self.current_resize_steps());
            let current_screen = self.screen_cols();
            if self.shared_main_screen_cols == Some(current_screen) {
                if let Some(cols) = self.shared_main_cols {
                    return Some(cols);
                }
            }
            if self.has_known_screen_cols() {
                return Some(
                    percent_to_cols(pct, current_screen)
                        .clamp(MIN_SIDEBAR_COLS, self.max_allowed_width()),
                );
            }
            if let Some(cols) = self.shared_main_cols {
                return Some(cols);
            }
        }
        let cols = self.shared_main_cols?;
        let current_screen = self.screen_cols();
        if self.shared_main_screen_cols == Some(current_screen) {
            return Some(cols);
        }
        Some(cols)
    }

    fn record_shared_main_width(&mut self, cols: usize) {
        if cols == 0 {
            return;
        }
        let screen_cols = self.screen_cols();
        self.sidebar_width = cols;
        self.shared_main_cols = Some(cols);
        self.shared_main_screen_cols = Some(screen_cols);
        let pct = if let Some(steps) = self.shared_resize_steps {
            steps_to_percent(steps)
        } else if self.has_known_screen_cols() {
            let snapped = snap_percent_to_steps(width_to_percent(cols, screen_cols));
            self.shared_resize_steps = Some(snapped);
            steps_to_percent(snapped)
        } else {
            steps_to_percent(0)
        };
        self.shared_main_percent = Some(pct);
        self.state_dirty = true;
    }

    fn send_resize_step(&mut self, slot_id: SlotId, resize: Resize) {
        #[cfg(test)]
        self.test_resize_log.push((slot_id, resize));
        let strategy = ResizeStrategy {
            resize,
            direction: Some(Direction::Right),
            invert_on_boundaries: false,
        };
        host_resize_pane_with_id(strategy, PaneId::Plugin(slot_id));
    }

    fn grow_all_main_slots(&mut self, source_slot_id: SlotId) {
        if self.renaming.is_some() {
            self.finish_rename(false);
        }
        let screen_cols = self.screen_cols();
        let main_floor_cols = if self.has_known_screen_cols() {
            let min_usable = min_usable_steps_for_screen(screen_cols);
            percent_to_cols(steps_to_percent(min_usable), screen_cols)
        } else {
            DEFAULT_SIDEBAR_WIDTH
        };

        match self.sidebar_tier {
            SidebarTier::Narrow => {
                if self.has_role_peer(SlotRole::Medium) && main_floor_cols > MEDIUM_SIDEBAR_WIDTH {
                    self.switch_to_tier(SidebarTier::Medium, false);
                } else {
                    self.switch_to_tier(SidebarTier::Main, false);
                }
                return;
            }
            SidebarTier::Medium => {
                self.switch_to_tier(SidebarTier::Main, false);
                return;
            }
            SidebarTier::Main => {}
        }

        let source_cols = self.live_slot_cols(source_slot_id);
        let max_cols = self.max_allowed_width();
        let current_steps = self.target_expanded_steps();
        let max_steps = max_steps_for_screen(screen_cols);
        if source_cols == 0 || source_cols >= max_cols || current_steps >= max_steps {
            return;
        }

        let next_steps = (current_steps + 1).min(max_steps);
        let expected_cols = if self.has_known_screen_cols() {
            percent_to_cols(steps_to_percent(next_steps), screen_cols).min(max_cols)
        } else {
            let step = self.observed_or_estimated_step(source_slot_id);
            source_cols.saturating_add(step).min(max_cols)
        };

        self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
        self.shared_resize_steps = Some(next_steps);
        self.shared_main_percent = Some(steps_to_percent(next_steps));
        self.record_shared_main_width(expected_cols);
        self.pending_master_resize_slot = Some(source_slot_id);

        let main_ids: Vec<SlotId> = self
            .slots
            .iter()
            .filter(|(_, s)| s.role == SlotRole::Main)
            .map(|(&id, _)| id)
            .collect();

        for id in main_ids {
            if self.is_slot_at_current_screen(id) {
                let obs_cols = if self
                    .slots
                    .get(&id)
                    .is_some_and(|s| s.pending_sync.is_none())
                {
                    let live = self.live_slot_cols(id);
                    (live > 0).then_some(live)
                } else {
                    None
                };
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.settled_sync = None;
                    slot.drift_attempts = 0;
                }
                self.sync_slot_to_steps(id, next_steps, obs_cols);
                if id != source_slot_id {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.cols = expected_cols;
                    }
                }
            } else if let Some(slot) = self.slots.get_mut(&id) {
                // Inactive tab is still in an old screen-width coordinate space (Zellij defers
                // resizing inactive tabs until activation). Leave it stale so its first active
                // render self-heals cleanly to `next_steps`.
                slot.reset_sync_tracking();
                slot.synced_width_epoch = 0;
            }
        }
    }

    /// Shrinks the sidebar by one step across `Main` -> `Medium` (16 cols) -> `Narrow` (12 cols)
    /// -> `Slim` (7 cols). Falls back cleanly when fixed tier slots are absent or would not
    /// actually narrow below `Main`'s floor.
    /// Returns `true` if the sidebar transitioned to collapsed (`Slim`) mode.
    fn shrink_all_main_slots(&mut self, source_slot_id: SlotId) -> bool {
        if self.renaming.is_some() {
            self.finish_rename(false);
        }
        match self.sidebar_tier {
            SidebarTier::Medium => {
                if self.has_role_peer(SlotRole::Narrow) {
                    self.switch_to_tier(SidebarTier::Narrow, false);
                    return false;
                }
                if self.has_slim_peer() {
                    self.set_collapsed(true);
                    return true;
                }
                return false;
            }
            SidebarTier::Narrow => {
                if self.has_slim_peer() {
                    self.set_collapsed(true);
                    return true;
                }
                return false;
            }
            SidebarTier::Main => {}
        }

        let source_cols = self.live_slot_cols(source_slot_id);
        let screen_cols = self.screen_cols();
        let current_steps = self.target_expanded_steps();
        let min_usable = if self.has_known_screen_cols() {
            min_usable_steps_for_screen(screen_cols)
        } else {
            0
        };
        let next_steps = current_steps.saturating_sub(1);
        let predicted_cols = if self.has_known_screen_cols() {
            percent_to_cols(steps_to_percent(next_steps), screen_cols)
        } else {
            source_cols.saturating_sub(self.observed_or_estimated_step(source_slot_id))
        };

        let hits_floor = current_steps == 0
            || (!self.has_known_screen_cols() && !can_shrink_natively(source_cols, screen_cols))
            || (self.has_known_screen_cols()
                && (current_steps <= min_usable || predicted_cols < MIN_EXPANDED_COLS));

        if hits_floor {
            let restore_steps = current_steps.max(min_usable);
            self.shared_resize_steps = Some(restore_steps);
            self.shared_main_percent = Some(steps_to_percent(restore_steps));
            let current_main_cols = if self.has_known_screen_cols() {
                percent_to_cols(steps_to_percent(restore_steps), screen_cols)
            } else {
                source_cols
            };

            if current_main_cols > MEDIUM_SIDEBAR_WIDTH && self.has_role_peer(SlotRole::Medium) {
                self.switch_to_tier(SidebarTier::Medium, false);
                return false;
            }
            if current_main_cols > NARROW_SIDEBAR_WIDTH && self.has_role_peer(SlotRole::Narrow) {
                self.switch_to_tier(SidebarTier::Narrow, false);
                return false;
            }
            if self.has_slim_peer() {
                self.set_collapsed(true);
                return true;
            }
            return false;
        }

        let expected_cols = if self.has_known_screen_cols() {
            predicted_cols.max(MIN_EXPANDED_COLS)
        } else {
            let step = self.observed_or_estimated_step(source_slot_id);
            source_cols
                .saturating_sub(step)
                .max(MIN_EXPANDED_COLS)
        };

        self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
        self.shared_resize_steps = Some(next_steps);
        self.shared_main_percent = Some(steps_to_percent(next_steps));
        self.record_shared_main_width(expected_cols);
        self.pending_master_resize_slot = Some(source_slot_id);

        let main_ids: Vec<SlotId> = self
            .slots
            .iter()
            .filter(|(_, s)| s.role == SlotRole::Main)
            .map(|(&id, _)| id)
            .collect();

        for id in main_ids {
            if self.is_slot_at_current_screen(id) {
                let obs_cols = if self
                    .slots
                    .get(&id)
                    .is_some_and(|s| s.pending_sync.is_none())
                {
                    let live = self.live_slot_cols(id);
                    (live > 0).then_some(live)
                } else {
                    None
                };
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.settled_sync = None;
                    slot.drift_attempts = 0;
                }
                self.sync_slot_to_steps(id, next_steps, obs_cols);
                if id != source_slot_id {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.cols = expected_cols;
                    }
                }
            } else if let Some(slot) = self.slots.get_mut(&id) {
                slot.reset_sync_tracking();
                slot.synced_width_epoch = 0;
            }
        }

        false
    }

    fn maybe_fit_initial_width(&mut self, slot_id: SlotId, cols: usize) -> bool {
        if !self.permissions_granted || cols == 0 || !self.has_known_screen_cols() {
            return false;
        }
        if !self.persist_disabled && !self.state_loaded {
            return false;
        }
        let should_fit = self
            .slots
            .get(&slot_id)
            .is_some_and(|s| s.role == SlotRole::Main && !s.initial_width_fitted);
        if !should_fit {
            return false;
        }
        let target_steps = self.target_expanded_steps();
        if self.shared_resize_steps.is_none() {
            self.shared_resize_steps = Some(target_steps);
            self.shared_main_percent = Some(steps_to_percent(target_steps));
        }
        if !self.collapsed {
            self.sync_slot_to_steps(slot_id, target_steps, Some(cols));
        } else if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.initial_width_fitted = true;
            slot.synced_width_epoch = self.width_sync_epoch;
        }
        true
    }

    fn maybe_sync_slot_to_shared_width(&mut self, slot_id: SlotId, cols: usize) {
        if !self.permissions_granted || self.collapsed || cols == 0 {
            return;
        }
        if !self.persist_disabled && !self.state_loaded {
            return;
        }
        if self
            .slots
            .get(&slot_id)
            .is_none_or(|s| s.role != SlotRole::Main)
        {
            return;
        }

        let target_steps = self.target_expanded_steps();
        let has_screen = self.has_known_screen_cols();
        let screen_cols = if has_screen { self.screen_cols() } else { 0 };
        let on_active_tab = self.is_slot_on_active_tab(slot_id);
        let at_current_screen = self.is_slot_at_current_screen(slot_id);
        let stale_limit = self.pending_stale_limit();

        // 1. Track asynchronous multi-step batch resize completion without overshooting:
        // Zellij may deliver intermediate renders while draining a multi-step batch. As long as
        // `cols` is moving toward `target_steps`, absorb those renders without re-sending.
        let pending_opt = self.slots.get(&slot_id).and_then(|s| s.pending_sync);
        if let Some(mut pending) = pending_opt {
            if pending.target_steps != target_steps || pending.screen_cols != screen_cols {
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    slot.pending_sync = None;
                }
            } else if has_screen && at_current_screen {
                let obs = nearest_steps_for_cols(cols, screen_cols);
                if obs == pending.target_steps {
                    if let Some(slot) = self.slots.get_mut(&slot_id) {
                        slot.pending_sync = None;
                        slot.current_steps = target_steps;
                        slot.synced_width_epoch = self.width_sync_epoch;
                        slot.drift_attempts = 0;
                        slot.settled_sync = None;
                    }
                    return;
                }
                if cols != pending.last_seen_cols {
                    // Only reset stale counter on a meaningful step change (or >= 2 cols), so a
                    // 1-col rounding jitter (e.g. 18 <-> 19) cannot stall convergence indefinitely.
                    let prev_obs = nearest_steps_for_cols(pending.last_seen_cols, screen_cols);
                    let meaningful_move =
                        obs != prev_obs || cols.abs_diff(pending.last_seen_cols) >= 2;
                    pending.last_seen_cols = cols;
                    if meaningful_move {
                        pending.stale_renders = 0;
                    } else {
                        pending.stale_renders = pending.stale_renders.saturating_add(1);
                    }
                    if pending.stale_renders <= stale_limit {
                        if let Some(slot) = self.slots.get_mut(&slot_id) {
                            slot.pending_sync = Some(pending);
                            slot.current_steps = obs;
                        }
                        return;
                    }
                    if let Some(slot) = self.slots.get_mut(&slot_id) {
                        slot.pending_sync = None;
                        slot.current_steps = obs;
                    }
                } else {
                    pending.stale_renders = pending.stale_renders.saturating_add(1);
                    if pending.stale_renders <= stale_limit {
                        if let Some(slot) = self.slots.get_mut(&slot_id) {
                            slot.pending_sync = Some(pending);
                        }
                        return;
                    }
                    if let Some(slot) = self.slots.get_mut(&slot_id) {
                        slot.pending_sync = None;
                        slot.current_steps = obs;
                        if pending.last_seen_cols == pending.from_cols {
                            slot.settled_sync = Some((screen_cols, target_steps));
                            return;
                        }
                    }
                }
            } else if cols != pending.last_seen_cols {
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    slot.pending_sync = None;
                }
            } else {
                pending.stale_renders = pending.stale_renders.saturating_add(1);
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    if pending.stale_renders <= stale_limit {
                        slot.pending_sync = Some(pending);
                        return;
                    }
                    slot.pending_sync = None;
                    slot.settled_sync = Some((screen_cols, target_steps));
                }
                return;
            }
        }

        if self.pending_master_resize_slot == Some(slot_id) {
            return;
        }
        if !at_current_screen {
            return;
        }

        // 2. Closed-loop drift detection on the active tab:
        // Zellij resets panes back to their KDL `base_percent` whenever the terminal window
        // resizes (deferred until an inactive tab becomes active). Send the full step delta in
        // one batch so the sidebar snaps smoothly in one jump; `PendingSync` prevents overshoot.
        let epoch = self.width_sync_epoch;
        if has_screen {
            if !on_active_tab {
                return;
            }
            if let Some(tab_id) = self.slot_to_tab_id.get(&slot_id) {
                if let Some(&tab_cols) = self.tab_display_cols.get(tab_id) {
                    if tab_cols > 0 && tab_cols.abs_diff(screen_cols) > 1 {
                        return;
                    }
                }
            }
            let observed_steps = nearest_steps_for_cols(cols, screen_cols);
            if observed_steps == target_steps {
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    slot.current_steps = target_steps;
                    slot.synced_width_epoch = epoch;
                    slot.drift_attempts = 0;
                    slot.settled_sync = None;
                }
                return;
            }
            let can_heal = self.slots.get(&slot_id).is_some_and(|s| {
                s.settled_sync != Some((screen_cols, target_steps))
                    && s.drift_attempts < MAX_DRIFT_SYNC_ATTEMPTS
            });
            if !can_heal {
                return;
            }
            if let Some(slot) = self.slots.get_mut(&slot_id) {
                slot.drift_attempts = slot.drift_attempts.saturating_add(1);
            }
            self.sync_slot_to_steps(slot_id, target_steps, Some(cols));
            return;
        }

        // 3. Epoch-based fallback for headless sessions (screen_cols unknown)
        let needs_sync = self.slots.get(&slot_id).is_some_and(|s| {
            s.role == SlotRole::Main
                && (s.synced_width_epoch < epoch || s.current_steps != target_steps)
        });
        if !needs_sync {
            return;
        }
        self.sync_slot_to_steps(slot_id, target_steps, None);
    }

    fn build_list_entries(&self) -> Vec<ListEntry> {
        let extra = if self.dormant_tabs.is_empty() {
            0
        } else {
            1 + self.dormant_tabs.len()
        };
        let mut entries = Vec::with_capacity(self.tabs.len() + extra);
        for tab_idx in 0..self.tabs.len() {
            entries.push(ListEntry::LiveTab(tab_idx));
        }
        if !self.dormant_tabs.is_empty() {
            entries.push(ListEntry::DormantHeader {
                count: self.dormant_tabs.len(),
            });
            for dormant_idx in 0..self.dormant_tabs.len() {
                entries.push(ListEntry::DormantTab(dormant_idx));
            }
        }
        entries
    }

    fn list_entry_count(&self) -> usize {
        if self.dormant_tabs.is_empty() {
            self.tabs.len()
        } else {
            self.tabs.len() + 1 + self.dormant_tabs.len()
        }
    }

    fn compute_layout(&self, rows: usize, cols: usize, compact: bool) -> RenderPlan {
        let mut plan_rows = Vec::with_capacity(rows);
        if rows == 0 || cols == 0 {
            return RenderPlan {
                rows: plan_rows,
                list_rows: 0,
                visible_tab_count: 0,
                is_overflowing: false,
            };
        }

        let inner_cols = content_width(cols);

        // Row 0: Top sidebar size/collapse control bar ([|<] ... [-] [+] or [>|])
        plan_rows.push(RowKind::ControlBar(control_bar_layout(inner_cols, compact)));

        // Row 1: Separator line between size control bar and action bar
        if rows >= 3 && plan_rows.len() < rows {
            plan_rows.push(RowKind::Separator);
        }

        // Row 2: Action bar ([ + New ] ... [ v ])
        if plan_rows.len() < rows {
            let (dropdown_start_col, dropdown_end_col) = action_bar_dropdown_cols(inner_cols);
            plan_rows.push(RowKind::ActionBar {
                dropdown_start_col,
                dropdown_end_col,
            });
        }

        // Reserve bottom row only while inline renaming is active
        let show_rename_hint = self.renaming.is_some() && rows >= 7;
        let reserved_bottom = usize::from(show_rename_hint);

        // Optional dropdown profile menu immediately below the action bar
        if self.dropdown_open && plan_rows.len() + reserved_bottom < rows {
            let max_menu_rows = rows
                .saturating_sub(plan_rows.len() + 1 + reserved_bottom)
                .max(1)
                .min(self.profiles.len());
            for profile_idx in 0..max_menu_rows {
                if plan_rows.len() + reserved_bottom < rows {
                    plan_rows.push(RowKind::ProfileItem { profile_idx });
                }
            }
        }

        // Separator line between action bar/menu and tab list
        if plan_rows.len() + reserved_bottom < rows {
            plan_rows.push(RowKind::Separator);
        }

        let entries = self.build_list_entries();
        let total_entries = entries.len();
        let list_rows = rows.saturating_sub(plan_rows.len() + reserved_bottom);
        let window = compute_tab_window(total_entries, list_rows, self.scroll_offset);
        let is_overflowing = total_entries > list_rows && list_rows > 0;

        if window.hidden_above > 0 && plan_rows.len() + reserved_bottom < rows {
            plan_rows.push(RowKind::OverflowUp {
                hidden: window.hidden_above,
            });
        }

        let (close_start_col, close_end_col) = if compact {
            (0, 0)
        } else {
            close_button_cols(inner_cols)
        };
        for offset in 0..window.visible_count {
            let entry_idx = window.scroll_offset + offset;
            if let Some(&entry) = entries.get(entry_idx) {
                if plan_rows.len() + reserved_bottom < rows {
                    let row_kind = match entry {
                        ListEntry::LiveTab(tab_idx) => RowKind::TabItem {
                            tab_idx,
                            close_start_col,
                            close_end_col,
                        },
                        ListEntry::DormantHeader { count } => RowKind::DormantHeader { count },
                        ListEntry::DormantTab(dormant_idx) => RowKind::DormantTabItem {
                            dormant_idx,
                            close_start_col,
                            close_end_col,
                        },
                    };
                    plan_rows.push(row_kind);
                }
            }
        }

        if window.hidden_below > 0 && plan_rows.len() + reserved_bottom < rows {
            plan_rows.push(RowKind::OverflowDown {
                hidden: window.hidden_below,
            });
        }

        while plan_rows.len() < rows.saturating_sub(reserved_bottom) {
            plan_rows.push(RowKind::Empty);
        }

        if show_rename_hint && plan_rows.len() < rows {
            plan_rows.push(RowKind::Hint);
        }

        while plan_rows.len() < rows {
            plan_rows.push(RowKind::Empty);
        }

        RenderPlan {
            rows: plan_rows,
            list_rows,
            visible_tab_count: window.visible_count,
            is_overflowing,
        }
    }

    fn ensure_active_visible(&mut self, rows: usize, cols: usize, compact: bool) {
        let plan = self.compute_layout(rows, cols, compact);
        let total = self.list_entry_count();
        if let Some(active_idx) = self.active_tab_index() {
            self.scroll_offset =
                adjust_scroll_for_active(total, plan.list_rows, self.scroll_offset, active_idx);
        } else {
            self.scroll_offset = clamp_scroll_offset(total, plan.list_rows, self.scroll_offset);
        }
    }

    fn ensure_active_visible_for_any_slot(&mut self) {
        let preferred_role = self.active_visible_role();
        let dims = self
            .slots
            .values()
            .find(|s| s.role == preferred_role && s.rows > 0)
            .or_else(|| self.slots.values().find(|s| s.rows > 0))
            .map(|s| (s.rows, s.cols, s.role == SlotRole::Slim))
            .unwrap_or((24, DEFAULT_SIDEBAR_WIDTH, self.collapsed));
        self.ensure_active_visible(dims.0, dims.1, dims.2);
    }

    fn launch_tab_with_meta(
        &mut self,
        tab_name: &str,
        command: &str,
        args: &[String],
        cwd: Option<&str>,
    ) {
        self.launch_tab_with_meta_and_launch_args(tab_name, command, args, args, cwd);
    }

    fn launch_tab_with_meta_and_launch_args(
        &mut self,
        tab_name: &str,
        command: &str,
        saved_args: &[String],
        launch_args: &[String],
        cwd: Option<&str>,
    ) {
        self.ensure_initialized();
        if self.renaming.is_some() {
            self.finish_rename(false);
        }
        self.dropdown_open = false;

        self.discover_self_location_if_needed();
        let plugin_location = self.resolved_plugin_location();
        let current_cols = self.active_main_width();
        // Always spawn every tab with the exact same `BASE_SIDEBAR_PERCENT` (8%) layout base so
        // Zellij resets all tabs identically on window resize or collapse/expand; the shared
        // target step width is then applied uniformly via closed-loop sync.
        let layout_base_percent = BASE_SIDEBAR_PERCENT;

        let mut next_config = self.raw_config.clone();
        next_config.insert("role".to_string(), "main".to_string());
        if is_concrete_plugin_location(&plugin_location) {
            next_config.insert("plugin_location".to_string(), plugin_location.clone());
        }
        next_config.insert("sidebar_width".to_string(), current_cols.to_string());
        next_config.insert(
            "base_percent".to_string(),
            layout_base_percent.to_string(),
        );

        let normalized_cwd = cwd
            .map(normalize_cwd_path)
            .filter(|c| !c.is_empty());

        let kdl = build_tab_layout_with_cwd(
            tab_name,
            command,
            launch_args,
            normalized_cwd.as_deref(),
            &plugin_location,
            layout_base_percent,
            &next_config,
        );
        #[cfg_attr(not(target_arch = "wasm32"), allow(unused_mut))]
        let mut created_ids = host_new_tabs_with_layout(&kdl);
        #[cfg_attr(not(target_arch = "wasm32"), allow(unused_mut))]
        let mut effective_cwd = normalized_cwd;

        // Fallback once without `cwd` if launching with a stale/removed directory failed on WASM
        #[cfg(target_arch = "wasm32")]
        if created_ids.is_empty() && effective_cwd.is_some() {
            let fallback_kdl = build_tab_layout_with_cwd(
                tab_name,
                command,
                launch_args,
                None,
                &plugin_location,
                layout_base_percent,
                &next_config,
            );
            created_ids = host_new_tabs_with_layout(&fallback_kdl);
            effective_cwd = None;
        }

        // Do not store symbolic "~" in live metadata; let PaneUpdate's get_pane_cwd() populate
        // the resolved absolute home path cleanly so dormant deduplication stays exact.
        let meta_cwd = effective_cwd.filter(|c| c != "~");
        let meta = LiveTabMeta {
            command: command.to_string(),
            args: saved_args.to_vec(),
            cwd: meta_cwd,
        };

        if let Some(&created_tab_id) = created_ids.first() {
            self.live_tab_meta.insert(created_tab_id, meta.clone());
            self.pending_launches.push(PendingLaunch {
                tab_id: Some(created_tab_id),
                name: tab_name.to_string(),
                meta,
            });
        } else {
            self.pending_launches.push(PendingLaunch {
                tab_id: None,
                name: tab_name.to_string(),
                meta,
            });
        }
        if self.pending_launches.len() > MAX_PENDING_LAUNCHES {
            let excess = self.pending_launches.len() - MAX_PENDING_LAUNCHES;
            self.pending_launches.drain(0..excess);
        }
    }

    fn open_profile_tab(&mut self, profile_idx: usize) {
        self.ensure_initialized();
        let Some(profile) = self.profiles.get(profile_idx).cloned() else {
            return;
        };
        let (launch_args, launch_cwd) =
            resolve_new_profile_launch(&profile.command, &profile.args, &self.new_tab_cwd);
        self.launch_tab_with_meta_and_launch_args(
            &profile.name,
            &profile.command,
            &profile.args,
            &launch_args,
            launch_cwd.as_deref(),
        );
    }

    fn wake_dormant_tab(&mut self, dormant_idx: usize) -> bool {
        if dormant_idx >= self.dormant_tabs.len() {
            return false;
        }
        let saved = self.dormant_tabs.remove(dormant_idx);
        let fallback_cmd = self
            .profiles
            .get(self.default_profile_idx)
            .or_else(|| self.profiles.first())
            .map(|p| p.command.as_str())
            .unwrap_or("powershell.exe")
            .to_string();
        let cmd = if saved.command.trim().is_empty() {
            fallback_cmd
        } else {
            saved.command
        };
        self.launch_tab_with_meta(&saved.name, &cmd, &saved.args, saved.cwd.as_deref());
        self.persist_state_if_ready();
        true
    }

    fn dismiss_dormant_tab(&mut self, dormant_idx: usize) -> bool {
        if dormant_idx >= self.dormant_tabs.len() {
            return false;
        }
        self.dormant_tabs.remove(dormant_idx);
        self.persist_state_if_ready();
        true
    }

    fn default_command_and_args(&self) -> (String, Vec<String>) {
        self.profiles
            .get(self.default_profile_idx)
            .or_else(|| self.profiles.first())
            .map(|p| (p.command.clone(), p.args.clone()))
            .unwrap_or_else(|| ("powershell.exe".to_string(), Vec::new()))
    }

    fn resolve_live_tab_meta(&self, tab: &TabInfo) -> LiveTabMeta {
        if let Some(meta) = self.live_tab_meta.get(&tab.tab_id) {
            let mut resolved = meta.clone();
            if resolved.cwd.is_none() {
                if let Some(&pane_id) = self.tab_primary_pane.get(&tab.tab_id) {
                    resolved.cwd = self.pane_cwds.get(&pane_id).cloned();
                }
            }
            if resolved.command.trim().is_empty() {
                let (cmd, args) = self.default_command_and_args();
                resolved.command = cmd;
                if resolved.args.is_empty() {
                    resolved.args = args;
                }
            }
            return resolved;
        }

        let (command, args) = self
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(tab.name.trim()))
            .map(|p| (p.command.clone(), p.args.clone()))
            .unwrap_or_else(|| self.default_command_and_args());
        let cwd = self
            .tab_primary_pane
            .get(&tab.tab_id)
            .and_then(|pane_id| self.pane_cwds.get(pane_id).cloned());
        LiveTabMeta { command, args, cwd }
    }

    fn build_persisted_state(&self) -> PersistedState {
        let mut saved_tabs = Vec::new();
        let mut live_ids = BTreeSet::new();

        for tab in &self.tabs {
            live_ids.insert(tab.tab_id);
            let meta = self.resolve_live_tab_meta(tab);
            saved_tabs.push(SavedTab {
                name: tab.name.clone(),
                command: meta.command,
                args: meta.args,
                cwd: meta.cwd,
            });
        }

        // Keep tabs that were just launched (e.g. woke from dormant) until TabUpdate confirms them
        for pending in &self.pending_launches {
            if let Some(id) = pending.tab_id {
                if live_ids.contains(&id) {
                    continue;
                }
            }
            saved_tabs.push(SavedTab {
                name: pending.name.clone(),
                command: pending.meta.command.clone(),
                args: pending.meta.args.clone(),
                cwd: pending.meta.cwd.clone(),
            });
        }

        for dormant in &self.dormant_tabs {
            saved_tabs.push(dormant.clone());
        }

        if saved_tabs.len() > MAX_SAVED_TABS {
            saved_tabs.truncate(MAX_SAVED_TABS);
        }

        let width_cols = self.shared_main_cols.or_else(|| {
            if self.sidebar_width >= MIN_SIDEBAR_COLS && self.sidebar_width != DEFAULT_SIDEBAR_WIDTH
            {
                Some(self.sidebar_width)
            } else {
                None
            }
        });

        let width_tier = match self.sidebar_tier {
            SidebarTier::Main => None,
            other => Some(other),
        };

        PersistedState {
            width_cols,
            width_percent: self.shared_main_percent,
            width_tier,
            collapsed: Some(self.collapsed),
            tabs: saved_tabs,
        }
    }

    fn persist_state_if_ready(&mut self) {
        if self.persist_disabled || !self.permissions_granted || !self.state_loaded {
            return;
        }
        self.persist_state_inner(false);
    }

    fn persist_state_force(&mut self) {
        if self.persist_disabled || !self.permissions_granted {
            return;
        }
        if !self.state_loaded {
            self.maybe_load_persisted_state(true);
        }
        self.persist_state_inner(true);
    }

    fn persist_state_inner(&mut self, force: bool) {
        let state = self.build_persisted_state();
        if state.tabs.is_empty() {
            return;
        }
        let kdl = serialize_persisted_state_kdl(&state);
        if !force && kdl == self.last_saved_kdl {
            return;
        }
        let layout_name = if self.state_layout_name.is_empty() {
            DEFAULT_STATE_LAYOUT_NAME.to_string()
        } else {
            self.state_layout_name.clone()
        };
        match host_save_layout(&layout_name, &kdl, true) {
            Ok(()) => {
                self.last_saved_kdl = kdl;
                self.state_dirty = false;
            }
            Err(err) => {
                eprintln!(
                    "vertical-tabs: save_layout({layout_name}) failed: {err}"
                );
            }
        }
    }

    fn maybe_load_persisted_state(&mut self, allow_without_pane_manifest: bool) -> bool {
        if self.state_loaded || !self.permissions_granted || self.tabs.is_empty() {
            return false;
        }
        if self.persist_disabled {
            self.state_loaded = true;
            return false;
        }
        if !allow_without_pane_manifest && !self.pane_manifest_seen {
            return false;
        }

        let layout_name = if self.state_layout_name.is_empty() {
            DEFAULT_STATE_LAYOUT_NAME.to_string()
        } else {
            self.state_layout_name.clone()
        };

        match host_dump_layout(&layout_name) {
            Ok(raw_kdl) => {
                let parsed = parse_persisted_state_kdl(&raw_kdl);
                self.apply_loaded_persisted_state(parsed, raw_kdl);
                true
            }
            Err(_) => {
                self.state_loaded = true;
                self.persist_state_if_ready();
                false
            }
        }
    }

    fn apply_loaded_persisted_state(&mut self, state: PersistedState, raw_kdl: String) {
        if let Some(pct) = state
            .width_percent
            .filter(|&p| (MIN_SIDEBAR_PERCENT..=MAX_SIDEBAR_PERCENT).contains(&p))
        {
            let snapped_steps = snap_percent_to_steps(pct);
            self.shared_resize_steps = Some(snapped_steps);
            self.shared_main_percent = Some(steps_to_percent(snapped_steps));
            self.shared_main_screen_cols = None;
            if let Some(cols) = state
                .width_cols
                .filter(|&c| (MIN_SIDEBAR_COLS..=MAX_SIDEBAR_COLS).contains(&c))
            {
                self.sidebar_width = cols;
                self.shared_main_cols = Some(cols);
            }
            self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
            self.pending_master_resize_slot = None;
            for slot in self.slots.values_mut() {
                if slot.role == SlotRole::Main {
                    slot.reset_sync_tracking();
                    slot.synced_width_epoch = 0;
                }
            }
        } else if let Some(cols) = state
            .width_cols
            .filter(|&c| (MIN_SIDEBAR_COLS..=MAX_SIDEBAR_COLS).contains(&c))
        {
            self.sidebar_width = cols;
            self.shared_main_cols = Some(cols);
            self.shared_main_screen_cols = if self.has_known_screen_cols() {
                let snapped = snap_percent_to_steps(width_to_percent(cols, self.screen_cols()));
                self.shared_resize_steps = Some(snapped);
                self.shared_main_percent = Some(steps_to_percent(snapped));
                Some(self.screen_cols())
            } else {
                None
            };
            self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
            self.pending_master_resize_slot = None;
            for slot in self.slots.values_mut() {
                if slot.role == SlotRole::Main {
                    slot.reset_sync_tracking();
                    slot.synced_width_epoch = 0;
                }
            }
        }

        if let Some(tier) = state.width_tier {
            if tier == SidebarTier::Main || self.has_role_peer(tier.as_role()) {
                self.sidebar_tier = tier;
            }
        }

        if state.collapsed == Some(true) && self.has_slim_peer() {
            self.collapsed = true;
            self.sync_all_slots_collapsed();
        } else if self.sidebar_tier != SidebarTier::Main {
            self.sync_all_slots_collapsed();
        }

        // Deduplicate against currently running startup live tab(s)
        let live_sigs: Vec<SavedTab> = self
            .tabs
            .iter()
            .map(|tab| {
                let meta = self.resolve_live_tab_meta(tab);
                SavedTab {
                    name: tab.name.clone(),
                    command: meta.command,
                    args: meta.args,
                    cwd: meta.cwd,
                }
            })
            .collect();
        let mut matched_live = vec![false; live_sigs.len()];
        let mut dormant = Vec::new();
        for saved in state.tabs {
            if let Some(idx) = live_sigs
                .iter()
                .enumerate()
                .position(|(i, live)| !matched_live[i] && saved_tab_matches_live(&saved, live))
            {
                matched_live[idx] = true;
            } else {
                dormant.push(saved);
            }
        }

        self.dormant_tabs = dormant;
        self.last_saved_kdl = raw_kdl;
        self.state_loaded = true;
    }

    fn reconcile_live_tabs(&mut self, previous_tab_ids: &BTreeSet<usize>) {
        let current_ids: BTreeSet<usize> = self.tabs.iter().map(|t| t.tab_id).collect();

        // Remove metadata for closed tabs
        self.live_tab_meta.retain(|id, _| current_ids.contains(id));
        self.tab_primary_pane
            .retain(|id, _| current_ids.contains(id));
        self.tab_display_cols
            .retain(|id, _| current_ids.contains(id));
        self.slot_to_tab_id
            .retain(|_, tab_id| current_ids.contains(tab_id));
        self.pane_to_tab
            .retain(|_, tab_id| current_ids.contains(tab_id));
        let active_panes: BTreeSet<u32> = self.pane_to_tab.keys().copied().collect();
        self.pane_cwds.retain(|pane_id, _| active_panes.contains(pane_id));

        // Attach pending launch metadata to newly created tabs
        for tab in &self.tabs {
            if previous_tab_ids.contains(&tab.tab_id) {
                continue;
            }
            if let Some(pos) = self
                .pending_launches
                .iter()
                .position(|p| p.tab_id == Some(tab.tab_id))
            {
                let pending = self.pending_launches.remove(pos);
                self.live_tab_meta
                    .entry(tab.tab_id)
                    .or_insert(pending.meta);
            } else if let Some(pos) = self
                .pending_launches
                .iter()
                .position(|p| p.tab_id.is_none() && p.name == tab.name)
            {
                let pending = self.pending_launches.remove(pos);
                self.live_tab_meta.insert(tab.tab_id, pending.meta);
            } else if let Some(pos) = self.pending_launches.iter().position(|p| p.tab_id.is_none())
            {
                let pending = self.pending_launches.remove(pos);
                self.live_tab_meta.insert(tab.tab_id, pending.meta);
            }
        }

        // Clear any pending launch whose explicit tab_id is now live
        self.pending_launches
            .retain(|p| p.tab_id.is_none_or(|id| !current_ids.contains(&id)));
    }

    fn handle_pane_update(&mut self, manifest: PaneManifest) -> bool {
        self.last_pane_manifest = Some(manifest);
        self.apply_cached_pane_manifest()
    }

    fn apply_cached_pane_manifest(&mut self) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let Some(manifest) = self.last_pane_manifest.clone() else {
            return false;
        };
        self.pane_manifest_seen = true;
        let mut changed = false;

        let tab_by_pos: BTreeMap<usize, TabInfo> = self
            .tabs
            .iter()
            .map(|t| (t.position, t.clone()))
            .collect();

        for (tab_pos, panes) in &manifest.panes {
            let Some(tab) = tab_by_pos.get(tab_pos) else {
                continue;
            };

            let mut tab_max_right = 0usize;
            let mut primary: Option<&PaneInfo> = None;
            for pane in panes {
                if !pane.is_floating && !pane.is_suppressed && !pane.exited && !pane.is_collapsed {
                    let right_edge = pane.pane_x.saturating_add(pane.pane_columns);
                    if right_edge > tab_max_right {
                        tab_max_right = right_edge;
                    }
                }
                if pane.is_plugin {
                    if !pane.exited {
                        self.slot_to_tab_id.insert(pane.id, tab.tab_id);
                        if !self.has_concrete_plugin_location() && self.slots.contains_key(&pane.id)
                        {
                            if let Some(loc) = extract_plugin_location_from_pane_info(pane) {
                                self.plugin_location = Some(loc);
                            }
                        }
                    }
                    continue;
                }
                if pane.exited {
                    continue;
                }
                self.pane_to_tab.insert(pane.id, tab.tab_id);
                let better = match primary {
                    None => true,
                    Some(cur) => {
                        let cur_score =
                            (usize::from(!cur.is_floating) * 2) + usize::from(cur.is_focused);
                        let next_score =
                            (usize::from(!pane.is_floating) * 2) + usize::from(pane.is_focused);
                        next_score > cur_score
                    }
                };
                if better {
                    primary = Some(pane);
                }
            }
            if tab_max_right > 0 {
                self.tab_display_cols.insert(tab.tab_id, tab_max_right);
            }

            if let Some(primary_pane) = primary {
                self.tab_primary_pane.insert(tab.tab_id, primary_pane.id);
                // Only query synchronous get_pane_cwd() once per newly seen pane here; ongoing
                // CWD updates are handled asynchronously by the 2s Timer, CwdChanged, and
                // BeforeClose so burst PaneUpdates during collapse/expand never stall UI input!
                if self.permissions_granted && !self.pane_cwds.contains_key(&primary_pane.id) {
                    if let Some(cwd) = self.detect_pane_cwd(primary_pane.id) {
                        self.pane_cwds.insert(primary_pane.id, cwd);
                    }
                }
                let known_cwd = self.pane_cwds.get(&primary_pane.id).cloned();

                if let Some(entry) = self.live_tab_meta.get_mut(&tab.tab_id) {
                    if known_cwd.is_some() && entry.cwd != known_cwd {
                        entry.cwd = known_cwd;
                        changed = true;
                    }
                } else {
                    let (command, args) = infer_command_and_args(
                        primary_pane,
                        tab,
                        &self.profiles,
                        self.default_profile_idx,
                    );
                    self.live_tab_meta.insert(
                        tab.tab_id,
                        LiveTabMeta {
                            command,
                            args,
                            cwd: known_cwd,
                        },
                    );
                    changed = true;
                }
            }
        }

        changed
    }

    fn handle_cwd_changed(&mut self, pane_id: PaneId, cwd: std::path::PathBuf) -> bool {
        let PaneId::Terminal(term_id) = pane_id else {
            return false;
        };
        let normalized = normalize_cwd_path(&cwd.to_string_lossy());
        if normalized.is_empty() {
            return false;
        }
        let prev = self.pane_cwds.insert(term_id, normalized.clone());
        let mut changed = prev.as_deref() != Some(normalized.as_str());

        if let Some(&tab_id) = self.pane_to_tab.get(&term_id) {
            if let Some(meta) = self.live_tab_meta.get_mut(&tab_id) {
                if meta.cwd.as_deref() != Some(normalized.as_str()) {
                    meta.cwd = Some(normalized);
                    changed = true;
                }
            } else if let Some(tab) = self.tabs.iter().find(|t| t.tab_id == tab_id).cloned() {
                let mut meta = self.resolve_live_tab_meta(&tab);
                meta.cwd = Some(normalized);
                self.live_tab_meta.insert(tab_id, meta);
                changed = true;
            }
        }
        changed
    }

    fn detect_pane_cwd(&self, pane_id: u32) -> Option<String> {
        if !self.permissions_granted {
            return None;
        }
        host_get_pane_cwd(PaneId::Terminal(pane_id))
    }

    fn refresh_all_live_cwds(&mut self) -> bool {
        if !self.permissions_granted {
            return false;
        }
        let mut changed = false;
        let pairs: Vec<(usize, u32)> = self
            .tab_primary_pane
            .iter()
            .map(|(&tab_id, &pane_id)| (tab_id, pane_id))
            .collect();
        for (tab_id, pane_id) in pairs {
            if let Some(cwd) = self.detect_pane_cwd(pane_id) {
                let prev = self.pane_cwds.insert(pane_id, cwd.clone());
                if prev.as_deref() != Some(cwd.as_str()) {
                    changed = true;
                }
                if let Some(meta) = self.live_tab_meta.get_mut(&tab_id) {
                    if meta.cwd.as_deref() != Some(cwd.as_str()) {
                        meta.cwd = Some(cwd);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    fn arm_cwd_poll_timer_if_needed(&mut self) {
        if !self.persist_disabled && self.permissions_granted && !self.cwd_timer_armed {
            self.cwd_timer_armed = true;
            host_set_timeout(CWD_POLL_INTERVAL_SECS);
        }
    }

    fn close_tab(&self, tab: &TabInfo) {
        if tab.tab_id > 0 {
            close_tab_with_id(tab.tab_id as u64);
        } else {
            close_tab_with_index(tab.position);
        }
    }

    fn start_rename(&mut self, slot_id: SlotId, tab_idx: usize) -> bool {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return false;
        };
        self.dropdown_open = false;
        self.renaming = Some(RenameState {
            slot_id,
            tab_id: tab.tab_id as u64,
            tab_position: tab.position,
            buffer: tab.name.clone(),
        });
        host_set_selectable_slot(slot_id, true);
        focus_plugin_pane(slot_id, false, false);
        true
    }

    fn finish_rename(&mut self, commit: bool) {
        if let Some(state) = self.renaming.take() {
            if commit {
                let new_name = state.buffer.trim();
                if !new_name.is_empty() {
                    if state.tab_id > 0 {
                        rename_tab_with_id(state.tab_id, new_name);
                    } else {
                        rename_tab((state.tab_position + 1) as u32, new_name);
                    }
                }
            }
            host_set_selectable_slot(state.slot_id, false);
        }
        move_focus(Direction::Right);
    }

    fn handle_control_bar_click(
        &mut self,
        slot_id: SlotId,
        slot_role: SlotRole,
        cols: usize,
        ctrl: ControlBarLayout,
        col: usize,
    ) -> RenderResponse {
        // Ignore stale clicks delivered to an outgoing slot mid-transition (e.g. Main slot
        // receiving a queued click right after collapsing into Slim or switching width tier).
        if slot_role != self.active_visible_role() {
            return RenderResponse::Nothing;
        }
        let is_slim = slot_role == SlotRole::Slim;
        self.dropdown_open = false;
        let inner_cols = content_width(cols);
        let hit_toggle = (is_slim && col < inner_cols)
            || (ctrl.toggle_end > ctrl.toggle_start
                && col >= ctrl.toggle_start
                && col < ctrl.toggle_end);
        if hit_toggle {
            self.set_collapsed(!self.collapsed);
            RenderResponse::All
        } else if !is_slim
            && ctrl.shrink_end > ctrl.shrink_start
            && col >= ctrl.shrink_start
            && col < ctrl.shrink_end
        {
            self.shrink_all_main_slots(slot_id);
            RenderResponse::All
        } else if !is_slim
            && ctrl.grow_end > ctrl.grow_start
            && col >= ctrl.grow_start
            && col < ctrl.grow_end
        {
            self.grow_all_main_slots(slot_id);
            RenderResponse::All
        } else {
            RenderResponse::Nothing
        }
    }

    fn handle_mouse(&mut self, slot_id: SlotId, mouse: Mouse) -> RenderResponse {
        let Some(slot_snapshot) = self.slots.get(&slot_id).cloned() else {
            return RenderResponse::Nothing;
        };
        let rows = slot_snapshot.rows.max(1);
        let cols = slot_snapshot.cols.max(1);
        let slot_role = slot_snapshot.role;
        let is_slim = slot_role == SlotRole::Slim;
        let compact = is_slim;
        let plan = self.compute_layout(rows, cols, compact);

        match mouse {
            Mouse::Hover(line, col) => {
                let cancelled_drag = self.tab_drag.take().is_some_and(|d| d.dragged);
                let mut changed = false;
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    let next_hover = if line >= 0 {
                        Some((line as usize, col))
                    } else {
                        None
                    };
                    if next_hover != slot.hover {
                        slot.hover = next_hover;
                        changed = true;
                    }
                }
                if cancelled_drag {
                    RenderResponse::All
                } else if changed {
                    RenderResponse::Slots(vec![slot_id])
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::LeftClick(line, col) => {
                self.tab_drag = None;
                if line < 0 {
                    return RenderResponse::Nothing;
                }
                if self.renaming.is_some() {
                    self.finish_rename(false);
                    return RenderResponse::All;
                }

                let row = line as usize;
                let Some(kind) = plan.rows.get(row).cloned() else {
                    return RenderResponse::Nothing;
                };
                match kind {
                    RowKind::ControlBar(ctrl) => {
                        self.handle_control_bar_click(slot_id, slot_role, cols, ctrl, col)
                    }
                    RowKind::ActionBar {
                        dropdown_start_col,
                        dropdown_end_col,
                    } => {
                        if col >= dropdown_start_col && col < dropdown_end_col {
                            self.dropdown_open = !self.dropdown_open;
                            self.ensure_active_visible(rows, cols, compact);
                            RenderResponse::All
                        } else if col < dropdown_start_col {
                            let default_idx = self.default_profile_idx;
                            self.open_profile_tab(default_idx);
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::ProfileItem { profile_idx } => {
                        self.open_profile_tab(profile_idx);
                        RenderResponse::All
                    }
                    RowKind::OverflowUp { .. } => {
                        self.dropdown_open = false;
                        let prev = self.scroll_offset;
                        self.scroll_offset = self.scroll_offset.saturating_sub(1);
                        if self.scroll_offset != prev {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::OverflowDown { .. } => {
                        self.dropdown_open = false;
                        let prev = self.scroll_offset;
                        self.scroll_offset = clamp_scroll_offset(
                            self.list_entry_count(),
                            plan.list_rows,
                            self.scroll_offset.saturating_add(1),
                        );
                        if self.scroll_offset != prev {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::TabItem {
                        tab_idx,
                        close_start_col,
                        close_end_col,
                    } => {
                        let was_open = self.dropdown_open;
                        self.dropdown_open = false;
                        let Some(tab) = self.tabs.get(tab_idx).cloned() else {
                            return if was_open {
                                RenderResponse::All
                            } else {
                                RenderResponse::Nothing
                            };
                        };
                        if tab.active
                            && close_end_col > close_start_col
                            && col >= close_start_col
                            && col < close_end_col
                        {
                            self.close_tab(&tab);
                        } else if !was_open && self.tabs.len() > 1 {
                            // Defer tab switch until Release when multiple tabs exist so dragging
                            // an inactive tab does not immediately switch tabs and break Zellij's
                            // mouse hold stream mid-drag.
                            self.tab_drag = Some(TabDragState {
                                role: slot_role,
                                source_tab_id: tab.tab_id,
                                source_position: tab_idx,
                                target_position: tab_idx,
                                dragged: false,
                                pending_switch_tab_position: if tab.active {
                                    None
                                } else {
                                    Some(tab.position)
                                },
                            });
                        } else {
                            host_switch_tab_to((tab.position + 1) as u32);
                        }
                        RenderResponse::All
                    }
                    RowKind::DormantTabItem {
                        dormant_idx,
                        close_start_col,
                        close_end_col,
                    } => {
                        let was_open = self.dropdown_open;
                        self.dropdown_open = false;
                        let changed = if close_end_col > close_start_col
                            && col >= close_start_col
                            && col < close_end_col
                        {
                            self.dismiss_dormant_tab(dormant_idx)
                        } else {
                            self.wake_dormant_tab(dormant_idx)
                        };
                        if changed || was_open {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::DormantHeader { .. }
                    | RowKind::Separator
                    | RowKind::Hint
                    | RowKind::Empty => {
                        if self.dropdown_open {
                            self.dropdown_open = false;
                            self.ensure_active_visible(rows, cols, compact);
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                }
            }
            Mouse::Hold(line, _col) => {
                let Some(mut drag) = self.tab_drag.clone() else {
                    return RenderResponse::Nothing;
                };
                if drag.role != slot_role || self.renaming.is_some() || self.dropdown_open {
                    return RenderResponse::Nothing;
                }
                let Some(next_target) = self.resolve_drag_target_position(&plan, line, true) else {
                    return RenderResponse::Nothing;
                };
                let prev_dragged = drag.dragged;
                let prev_target = drag.target_position;
                drag.target_position = next_target;
                if next_target != drag.source_position {
                    drag.dragged = true;
                    drag.pending_switch_tab_position = None;
                }
                let changed =
                    prev_dragged != drag.dragged || (drag.dragged && prev_target != next_target);
                self.tab_drag = Some(drag);
                if changed {
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::Release(line, _col) => {
                let Some(drag) = self.tab_drag.take() else {
                    return RenderResponse::Nothing;
                };
                if drag.role != slot_role {
                    return RenderResponse::Nothing;
                }
                if !drag.dragged {
                    if let Some(pos) = drag.pending_switch_tab_position {
                        host_switch_tab_to((pos + 1) as u32);
                    }
                    return RenderResponse::Nothing;
                }
                let final_target = self
                    .resolve_drag_target_position(&plan, line, false)
                    .unwrap_or(drag.target_position);
                if final_target != drag.source_position {
                    self.move_tab_to_position(drag.source_tab_id, final_target);
                }
                RenderResponse::All
            }
            Mouse::DoubleClick(line, col) => {
                self.tab_drag = None;
                if line < 0 {
                    return RenderResponse::Nothing;
                }
                let row = line as usize;
                let Some(kind) = plan.rows.get(row).cloned() else {
                    return RenderResponse::Nothing;
                };
                match kind {
                    // Clicking [|<] then immediately clicking [>|] (same coordinates) or rapidly
                    // tapping [-] / [+] arrives from Zellij as Mouse::DoubleClick. Handle control
                    // bar & overflow buttons identically to LeftClick so there is zero lag.
                    RowKind::ControlBar(ctrl) => {
                        self.handle_control_bar_click(slot_id, slot_role, cols, ctrl, col)
                    }
                    RowKind::OverflowUp { .. } => {
                        self.dropdown_open = false;
                        let prev = self.scroll_offset;
                        self.scroll_offset = self.scroll_offset.saturating_sub(1);
                        if self.scroll_offset != prev {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::OverflowDown { .. } => {
                        self.dropdown_open = false;
                        let prev = self.scroll_offset;
                        self.scroll_offset = clamp_scroll_offset(
                            self.list_entry_count(),
                            plan.list_rows,
                            self.scroll_offset.saturating_add(1),
                        );
                        if self.scroll_offset != prev {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    RowKind::TabItem { .. } if !is_slim => {
                        if self.try_start_rename_at(slot_id, &plan, row, col) {
                            RenderResponse::All
                        } else {
                            RenderResponse::Nothing
                        }
                    }
                    _ => RenderResponse::Nothing,
                }
            }
            Mouse::RightClick(line, col) => {
                self.tab_drag = None;
                if line < 0 || is_slim {
                    return RenderResponse::Nothing;
                }
                if self.try_start_rename_at(slot_id, &plan, line as usize, col) {
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::ScrollUp(_) => {
                self.tab_drag = None;
                if self.dropdown_open || self.renaming.is_some() {
                    return RenderResponse::Nothing;
                }
                let should_scroll = match self.wheel_mode {
                    WheelMode::Auto | WheelMode::Scroll => plan.is_overflowing,
                    WheelMode::Switch => false,
                };
                if should_scroll {
                    let prev = self.scroll_offset;
                    self.scroll_offset = self.scroll_offset.saturating_sub(1);
                    if self.scroll_offset != prev {
                        RenderResponse::All
                    } else {
                        RenderResponse::Nothing
                    }
                } else if self.wheel_mode != WheelMode::Scroll && self.tabs.len() > 1 {
                    if let Some(active_idx) = self.active_tab_index() {
                        let prev_idx = if active_idx == 0 {
                            self.tabs.len() - 1
                        } else {
                            active_idx - 1
                        };
                        if let Some(target) = self.tabs.get(prev_idx) {
                            host_switch_tab_to((target.position + 1) as u32);
                        }
                    }
                    RenderResponse::Nothing
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::ScrollDown(_) => {
                self.tab_drag = None;
                if self.dropdown_open || self.renaming.is_some() {
                    return RenderResponse::Nothing;
                }
                let should_scroll = match self.wheel_mode {
                    WheelMode::Auto | WheelMode::Scroll => plan.is_overflowing,
                    WheelMode::Switch => false,
                };
                if should_scroll {
                    let prev = self.scroll_offset;
                    self.scroll_offset = clamp_scroll_offset(
                        self.list_entry_count(),
                        plan.list_rows,
                        self.scroll_offset.saturating_add(1),
                    );
                    if self.scroll_offset != prev {
                        RenderResponse::All
                    } else {
                        RenderResponse::Nothing
                    }
                } else if self.wheel_mode != WheelMode::Scroll && self.tabs.len() > 1 {
                    if let Some(active_idx) = self.active_tab_index() {
                        let next_idx = (active_idx + 1) % self.tabs.len();
                        if let Some(target) = self.tabs.get(next_idx) {
                            host_switch_tab_to((target.position + 1) as u32);
                        }
                    }
                    RenderResponse::Nothing
                } else {
                    RenderResponse::Nothing
                }
            }
            _ => RenderResponse::Nothing,
        }
    }

    fn sync_tabs_with_custom_order(&mut self, mut tab_info: Vec<TabInfo>) {
        tab_info.sort_by_key(|t| t.position);
        let live_ids: BTreeSet<usize> = tab_info.iter().map(|t| t.tab_id).collect();
        // Zellij 0.46.1 assigns `tab_id` starting at 0 (0, 1, 2, ...), so 0 is a valid tab ID.
        // Only fall back to server position order if duplicate IDs are present (e.g., synthetic tests).
        if live_ids.len() != tab_info.len() {
            self.tabs = tab_info;
            self.tab_order.clear();
            return;
        }
        self.tab_order.retain(|id| live_ids.contains(id));
        for tab in &tab_info {
            if !self.tab_order.contains(&tab.tab_id) {
                self.tab_order.push(tab.tab_id);
            }
        }
        let mut by_id: BTreeMap<usize, TabInfo> =
            tab_info.into_iter().map(|t| (t.tab_id, t)).collect();
        let mut ordered = Vec::with_capacity(self.tab_order.len());
        for &id in &self.tab_order {
            if let Some(tab) = by_id.remove(&id) {
                ordered.push(tab);
            }
        }
        self.tabs = ordered;
    }

    fn resolve_drag_target_position(
        &mut self,
        plan: &RenderPlan,
        line: isize,
        allow_scroll: bool,
    ) -> Option<usize> {
        if self.tabs.is_empty() {
            return None;
        }
        let max_idx = self.tabs.len().saturating_sub(1);
        if line < 0 {
            return Some(0);
        }
        let row = line as usize;
        match plan.rows.get(row) {
            Some(RowKind::TabItem { tab_idx, .. }) => Some((*tab_idx).min(max_idx)),
            Some(RowKind::OverflowUp { .. }) => {
                if allow_scroll {
                    self.scroll_offset = self.scroll_offset.saturating_sub(1);
                }
                plan.rows
                    .iter()
                    .find_map(|k| match k {
                        RowKind::TabItem { tab_idx, .. } => Some((*tab_idx).min(max_idx)),
                        _ => None,
                    })
                    .or(Some(0))
            }
            Some(RowKind::OverflowDown { .. }) => {
                if allow_scroll {
                    self.scroll_offset = clamp_scroll_offset(
                        self.list_entry_count(),
                        plan.list_rows,
                        self.scroll_offset.saturating_add(1),
                    );
                }
                plan.rows
                    .iter()
                    .rev()
                    .find_map(|k| match k {
                        RowKind::TabItem { tab_idx, .. } => Some((*tab_idx).min(max_idx)),
                        _ => None,
                    })
                    .or(Some(max_idx))
            }
            Some(
                RowKind::ControlBar(_)
                | RowKind::ActionBar { .. }
                | RowKind::Separator
                | RowKind::ProfileItem { .. },
            ) => Some(0),
            Some(
                RowKind::DormantHeader { .. }
                | RowKind::DormantTabItem { .. }
                | RowKind::Hint
                | RowKind::Empty,
            )
            | None => Some(max_idx),
        }
    }

    fn move_tab_to_position(&mut self, tab_id: usize, target_idx: usize) -> bool {
        if self.tabs.len() <= 1 || target_idx >= self.tabs.len() {
            return false;
        }
        let Some(from_idx) = self.tabs.iter().position(|t| t.tab_id == tab_id) else {
            return false;
        };
        if from_idx == target_idx {
            return false;
        }
        let tab = self.tabs.remove(from_idx);
        self.tabs.insert(target_idx, tab);
        let unique_ids: BTreeSet<usize> = self.tabs.iter().map(|t| t.tab_id).collect();
        if unique_ids.len() == self.tabs.len() {
            self.tab_order = self.tabs.iter().map(|t| t.tab_id).collect();
        }
        self.state_dirty = true;
        true
    }

    fn try_start_rename_at(
        &mut self,
        slot_id: SlotId,
        plan: &RenderPlan,
        row: usize,
        col: usize,
    ) -> bool {
        let Some(RowKind::TabItem {
            tab_idx,
            close_start_col,
            close_end_col,
        }) = plan.rows.get(row).cloned()
        else {
            return false;
        };
        if let Some(tab) = self.tabs.get(tab_idx) {
            if tab.active
                && close_end_col > close_start_col
                && col >= close_start_col
                && col < close_end_col
            {
                return false;
            }
        }
        self.start_rename(slot_id, tab_idx)
    }

    fn handle_key(&mut self, key: KeyWithModifier) -> RenderResponse {
        if let Some(ref mut state) = self.renaming {
            if key.is_key_without_modifier(BareKey::Enter) {
                self.finish_rename(true);
                return RenderResponse::All;
            }
            if key.is_key_without_modifier(BareKey::Esc)
                || key.is_key_with_ctrl_modifier(BareKey::Char('c'))
            {
                self.finish_rename(false);
                return RenderResponse::All;
            }
            if key.is_key_without_modifier(BareKey::Backspace) {
                state.buffer.pop();
                return RenderResponse::All;
            }
            if key.is_key_with_ctrl_modifier(BareKey::Char('u')) {
                state.buffer.clear();
                return RenderResponse::All;
            }
            if let BareKey::Char(c) = key.bare_key {
                let has_ctrl_or_alt = key.has_modifiers(&[KeyModifier::Ctrl])
                    || key.has_modifiers(&[KeyModifier::Alt])
                    || key.has_modifiers(&[KeyModifier::Super]);
                if !has_ctrl_or_alt && !c.is_control() {
                    if key.has_modifiers(&[KeyModifier::Shift]) && c.is_ascii_lowercase() {
                        state.buffer.push(c.to_ascii_uppercase());
                    } else {
                        state.buffer.push(c);
                    }
                    return RenderResponse::All;
                }
            }
            return RenderResponse::Nothing;
        }

        if key.is_key_without_modifier(BareKey::Esc) {
            let changed = self.dropdown_open;
            self.dropdown_open = false;
            if self.permissions_granted {
                self.sync_all_slots_unselectable();
                move_focus(Direction::Right);
            }
            if changed {
                return RenderResponse::All;
            }
        }
        RenderResponse::Nothing
    }

    fn handle_pasted_text(&mut self, text: String) -> RenderResponse {
        let Some(ref mut state) = self.renaming else {
            return RenderResponse::Nothing;
        };
        let cleaned = sanitize_rename_input(&text);
        if cleaned.is_empty() {
            return RenderResponse::Nothing;
        }
        state.buffer.push_str(&cleaned);
        RenderResponse::All
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn render_frame_for_slot(
        &self,
        rows: usize,
        cols: usize,
        role: SlotRole,
        hover: Option<(usize, usize)>,
    ) -> String {
        self.render_frame_and_cursor_for_slot(None, rows, cols, role, hover)
            .0
    }

    fn render_frame_and_cursor_for_slot(
        &self,
        slot_id: Option<SlotId>,
        rows: usize,
        cols: usize,
        role: SlotRole,
        hover: Option<(usize, usize)>,
    ) -> (String, Option<(usize, usize)>) {
        if rows == 0 || cols == 0 {
            return (String::new(), None);
        }

        let compact = role == SlotRole::Slim;
        let plan = self.compute_layout(rows, cols, compact);
        let has_border = cols >= 2;
        let inner_cols = content_width(cols);
        let track_rename_cursor = self
            .renaming
            .as_ref()
            .is_some_and(|r| slot_id.is_none_or(|id| r.slot_id == id));

        let mut out = String::with_capacity(rows * (cols + 32));
        let mut cursor_pos = None;
        for (row_idx, kind) in plan.rows.iter().enumerate() {
            let _ = write!(out, "\x1b[{};1H{}", row_idx + 1, RESET);
            match kind {
                RowKind::ControlBar(ctrl) => {
                    self.write_control_bar(&mut out, row_idx, inner_cols, *ctrl, compact, hover);
                }
                RowKind::ActionBar {
                    dropdown_start_col,
                    dropdown_end_col,
                } => {
                    self.write_action_bar(
                        &mut out,
                        row_idx,
                        inner_cols,
                        *dropdown_start_col,
                        *dropdown_end_col,
                        hover,
                    );
                }
                RowKind::ProfileItem { profile_idx } => {
                    self.write_profile_row(
                        &mut out,
                        row_idx,
                        inner_cols,
                        *profile_idx,
                        compact,
                        hover,
                    );
                }
                RowKind::Separator => {
                    let _ = write!(out, "{}{}", FG_BORDER, "─".repeat(inner_cols));
                }
                RowKind::OverflowUp { hidden } => {
                    self.write_overflow_row(&mut out, row_idx, inner_cols, '^', *hidden, hover);
                }
                RowKind::OverflowDown { hidden } => {
                    self.write_overflow_row(&mut out, row_idx, inner_cols, 'v', *hidden, hover);
                }
                RowKind::TabItem {
                    tab_idx,
                    close_start_col,
                    close_end_col,
                } => {
                    if let Some(cursor_x) = self.write_tab_row(
                        &mut out,
                        row_idx,
                        inner_cols,
                        *tab_idx,
                        *close_start_col,
                        *close_end_col,
                        compact,
                        hover,
                    ) {
                        if track_rename_cursor {
                            cursor_pos = Some((cursor_x, row_idx));
                        }
                    }
                }
                RowKind::DormantHeader { count } => {
                    self.write_dormant_header_row(&mut out, inner_cols, *count, compact);
                }
                RowKind::DormantTabItem {
                    dormant_idx,
                    close_start_col,
                    close_end_col,
                } => {
                    self.write_dormant_tab_row(
                        &mut out,
                        row_idx,
                        inner_cols,
                        *dormant_idx,
                        *close_start_col,
                        *close_end_col,
                        compact,
                        hover,
                    );
                }
                RowKind::Hint => {
                    let hint =
                        truncate_to_width(" Enter:OK  Esc:Cancel", inner_cols, &self.ellipsis);
                    let padded = pad_to_width(&hint, inner_cols);
                    let _ = write!(out, "{}{}{}", DIM, FG_MUTED, padded);
                }
                RowKind::Empty => {
                    if row_idx == 4 && !self.permissions_granted && self.tabs.is_empty() {
                        let msg =
                            truncate_to_width(" Grant permission (y)", inner_cols, &self.ellipsis);
                        let padded = pad_to_width(&msg, inner_cols);
                        let _ = write!(out, "{}{}", FG_MUTED, padded);
                    } else {
                        out.push_str(&" ".repeat(inner_cols));
                    }
                }
            }
            if has_border {
                let border_ch = if matches!(kind, RowKind::Separator | RowKind::DormantHeader { .. })
                {
                    '┤'
                } else {
                    '│'
                };
                let _ = write!(out, "{}{}{}", RESET, FG_BORDER, border_ch);
            }
            out.push_str(RESET);
        }
        (out, cursor_pos)
    }

    fn write_control_bar(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        ctrl: ControlBarLayout,
        compact: bool,
        hover: Option<(usize, usize)>,
    ) {
        let hovered_col = hover.filter(|(r, _)| *r == row_idx).map(|(_, c)| c);
        let hover_toggle =
            hovered_col.is_some_and(|c| c >= ctrl.toggle_start && c < ctrl.toggle_end);
        let hover_shrink =
            hovered_col.is_some_and(|c| c >= ctrl.shrink_start && c < ctrl.shrink_end);
        let hover_grow = hovered_col.is_some_and(|c| c >= ctrl.grow_start && c < ctrl.grow_end);

        if compact {
            let toggle_w = ctrl.toggle_end.saturating_sub(ctrl.toggle_start);
            let btn = if toggle_w >= 4 { "[>|]" } else { "[>]" };
            let btn_fit = truncate_to_width(btn, toggle_w, "");
            let left_pad = ctrl.toggle_start;
            let right_pad = inner_cols.saturating_sub(ctrl.toggle_start + display_width(&btn_fit));
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(left_pad));
            if hover_toggle {
                let _ = write!(out, "{}{}{}{}", BG_BTN_ACTIVE, BOLD, FG_BRIGHT, btn_fit);
            } else {
                let _ = write!(out, "{}{}{}", BG_BTN, FG_ACCENT, btn_fit);
            }
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(right_pad));
            return;
        }

        let toggle_w = ctrl.toggle_end.saturating_sub(ctrl.toggle_start);
        let toggle_label = if toggle_w >= 4 { "[|<]" } else { "[<]" };
        let shrink_label = "[-]";
        let grow_label = "[+]";

        let mut cursor_col = 0usize;
        if toggle_w > 0 {
            let left_pad = ctrl.toggle_start;
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(left_pad));
            let fit_toggle = truncate_to_width(toggle_label, toggle_w, "");
            if hover_toggle {
                let _ = write!(
                    out,
                    "{}{}{}{}",
                    BG_BTN_ACTIVE, BOLD, FG_BRIGHT, fit_toggle
                );
            } else {
                let _ = write!(out, "{}{}{}", BG_BTN, FG_ACCENT, fit_toggle);
            }
            cursor_col = ctrl.toggle_end;
        }

        if ctrl.shrink_end > ctrl.shrink_start {
            let mid_gap = ctrl.shrink_start.saturating_sub(cursor_col);
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(mid_gap));
            if hover_shrink {
                let _ = write!(
                    out,
                    "{}{}{}{}",
                    BG_BTN_ACTIVE, BOLD, FG_BRIGHT, shrink_label
                );
            } else {
                let _ = write!(out, "{}{}{}", BG_BTN, FG_TEXT, shrink_label);
            }
            cursor_col = ctrl.shrink_end;
        }

        if ctrl.grow_end > ctrl.grow_start {
            let between = ctrl.grow_start.saturating_sub(cursor_col);
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(between));
            let grow_w = ctrl.grow_end.saturating_sub(ctrl.grow_start);
            let fit_grow = truncate_to_width(grow_label, grow_w, "");
            if hover_grow {
                let _ = write!(out, "{}{}{}{}", BG_BTN_ACTIVE, BOLD, FG_BRIGHT, fit_grow);
            } else {
                let _ = write!(out, "{}{}{}", BG_BTN, FG_TEXT, fit_grow);
            }
            cursor_col = ctrl.grow_end;
        }

        let tail = inner_cols.saturating_sub(cursor_col);
        let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(tail));
    }

    fn write_action_bar(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        dropdown_start_col: usize,
        dropdown_end_col: usize,
        hover: Option<(usize, usize)>,
    ) {
        let hover_on_row = hover.filter(|(r, _)| *r == row_idx).map(|(_, c)| c);
        let hover_new = hover_on_row.is_some_and(|c| c < dropdown_start_col);
        let hover_dd =
            hover_on_row.is_some_and(|c| c >= dropdown_start_col && c < dropdown_end_col);

        let dd_arrow = if self.dropdown_open { '^' } else { 'v' };

        if inner_cols >= 16 {
            let new_label = "[ + New ]";
            let dd_label = format!("[ {dd_arrow} ]");
            let left_pad = 1usize;
            let right_pad = 1usize;
            let gap = inner_cols
                .saturating_sub(left_pad + new_label.len() + dd_label.len() + right_pad);

            out.push_str(&" ".repeat(left_pad));
            let new_bg = if hover_new { BG_BTN_ACTIVE } else { BG_BTN };
            let _ = write!(out, "{}{}{}{}{}", new_bg, BOLD, FG_BRIGHT, new_label, RESET);
            out.push_str(&" ".repeat(gap));
            let (dd_bg, dd_fg) = if self.dropdown_open || hover_dd {
                (BG_BTN_ACTIVE, FG_BRIGHT)
            } else {
                (BG_BTN, FG_ACCENT)
            };
            let _ = write!(out, "{}{}{}{}{}", dd_bg, BOLD, dd_fg, dd_label, RESET);
            out.push_str(&" ".repeat(right_pad));
        } else if inner_cols >= 11 {
            let new_label = "[+ New]";
            let dd_label = format!("[{dd_arrow}]");
            let right_pad = 1usize;
            let gap = inner_cols.saturating_sub(new_label.len() + dd_label.len() + right_pad);
            let new_bg = if hover_new { BG_BTN_ACTIVE } else { BG_BTN };
            let _ = write!(out, "{}{}{}{}{}", new_bg, BOLD, FG_BRIGHT, new_label, RESET);
            out.push_str(&" ".repeat(gap));
            let (dd_bg, dd_fg) = if self.dropdown_open || hover_dd {
                (BG_BTN_ACTIVE, FG_BRIGHT)
            } else {
                (BG_BTN, FG_ACCENT)
            };
            let _ = write!(out, "{}{}{}{}{}", dd_bg, BOLD, dd_fg, dd_label, RESET);
            out.push_str(&" ".repeat(right_pad));
        } else if inner_cols >= 6 {
            let new_label = "[+]";
            let dd_label = format!("[{dd_arrow}]");
            let gap = inner_cols.saturating_sub(new_label.len() + dd_label.len());
            let new_bg = if hover_new { BG_BTN_ACTIVE } else { BG_BTN };
            let _ = write!(out, "{}{}{}{}{}", new_bg, BOLD, FG_BRIGHT, new_label, RESET);
            out.push_str(&" ".repeat(gap));
            let (dd_bg, dd_fg) = if self.dropdown_open || hover_dd {
                (BG_BTN_ACTIVE, FG_BRIGHT)
            } else {
                (BG_BTN, FG_ACCENT)
            };
            let _ = write!(out, "{}{}{}{}{}", dd_bg, BOLD, dd_fg, dd_label, RESET);
        } else {
            let text = truncate_to_width(&format!("+{dd_arrow}"), inner_cols, &self.ellipsis);
            let _ = write!(
                out,
                "{}{}{}",
                BG_BTN,
                FG_BRIGHT,
                pad_to_width(&text, inner_cols)
            );
        }
    }

    fn write_profile_row(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        profile_idx: usize,
        compact: bool,
        hover: Option<(usize, usize)>,
    ) {
        let Some(profile) = self.profiles.get(profile_idx) else {
            out.push_str(&" ".repeat(inner_cols));
            return;
        };
        let hovered = hover.is_some_and(|(r, _)| r == row_idx);
        let is_default = profile_idx == self.default_profile_idx;

        let prefix = if compact {
            if is_default {
                ">"
            } else {
                " "
            }
        } else if is_default {
            " > "
        } else {
            "   "
        };
        let prefix_w = display_width(prefix);
        let right_margin = usize::from(!compact);
        let name_budget = inner_cols.saturating_sub(prefix_w + right_margin);
        let label = truncate_to_width(&profile.name, name_budget, &self.ellipsis);
        let full = pad_to_width(&format!("{prefix}{label}"), inner_cols);

        if hovered {
            let _ = write!(out, "{}{}{}{}", BG_MENU_HOVER, BOLD, FG_BRIGHT, full);
        } else if is_default {
            let rest = pad_to_width(&label, inner_cols.saturating_sub(prefix_w));
            let _ = write!(
                out,
                "{}{}{}{}{}{}",
                BG_MENU, FG_ACCENT, prefix, FG_BRIGHT, rest, RESET
            );
        } else {
            let _ = write!(out, "{}{}{}", BG_MENU, FG_TEXT, full);
        }
    }

    fn write_overflow_row(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        arrow: char,
        hidden: usize,
        hover: Option<(usize, usize)>,
    ) {
        let hovered = hover.is_some_and(|(r, _)| r == row_idx);
        let label = if inner_cols >= 8 {
            truncate_to_width(&format!("{arrow} +{hidden}"), inner_cols, &self.ellipsis)
        } else {
            truncate_to_width(&format!("{arrow}+{hidden}"), inner_cols, &self.ellipsis)
        };
        let centered = center_to_width(&label, inner_cols);
        if hovered {
            let _ = write!(out, "{}{}{}{}", BG_BTN_ACTIVE, BOLD, FG_BRIGHT, centered);
        } else {
            let _ = write!(out, "{}{}{}", BG_OVERFLOW, FG_ACCENT, centered);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write_tab_row(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        tab_idx: usize,
        close_start_col: usize,
        close_end_col: usize,
        compact: bool,
        hover: Option<(usize, usize)>,
    ) -> Option<usize> {
        let Some(tab) = self.tabs.get(tab_idx) else {
            out.push_str(&" ".repeat(inner_cols));
            return None;
        };

        // Inline rename rendering
        if let Some(ref rename) = self.renaming {
            let matches = (rename.tab_id > 0 && rename.tab_id == tab.tab_id as u64)
                || (rename.tab_id == 0 && rename.tab_position == tab.position);
            if matches {
                let prefix = "> ";
                let available = inner_cols.saturating_sub(display_width(prefix) + 1);
                let visible_buf = tail_to_width(&rename.buffer, available);
                let cursor_x = (display_width(prefix) + display_width(&visible_buf))
                    .min(inner_cols.saturating_sub(1));
                let line = pad_to_width(&format!("{prefix}{visible_buf}_"), inner_cols);
                let _ = write!(out, "{}{}{}{}", BG_RENAME, BOLD, FG_BRIGHT, line);
                return Some(cursor_x);
            }
        }

        let hovered_col = hover.filter(|(r, _)| *r == row_idx).map(|(_, c)| c);
        let hovered_row = hovered_col.is_some();
        let active_drag = self.tab_drag.as_ref().filter(|d| d.dragged);
        let is_drag_source = active_drag.is_some_and(|d| d.source_tab_id == tab.tab_id);
        let drag_drop_up = active_drag.and_then(|d| {
            if d.target_position == tab_idx && d.source_tab_id != tab.tab_id {
                Some(d.target_position < d.source_position)
            } else {
                None
            }
        });
        let tab_num = tab_idx + 1;
        let bell_mark = if tab.has_bell_notification || tab.is_flashing_bell {
            "!"
        } else {
            ""
        };

        // Compact / collapsed 7-col slim rail mode
        if compact {
            let num_label = if bell_mark.is_empty() {
                format!("{tab_num}")
            } else {
                format!("{tab_num}{bell_mark}")
            };
            if let Some(moving_up) = drag_drop_up {
                let marker = if moving_up { "▲" } else { "▼" };
                let rest_w = inner_cols.saturating_sub(display_width(marker));
                let body = center_to_width(&truncate_to_width(&num_label, rest_w, ""), rest_w);
                let _ = write!(
                    out,
                    "{}{}{}{}{}{}",
                    BG_BTN_ACTIVE, FG_ACCENT, marker, BOLD, FG_BRIGHT, body
                );
            } else if is_drag_source {
                let marker = if inner_cols >= 4 { "↕" } else { "" };
                let rest_w = inner_cols.saturating_sub(display_width(marker));
                let body = center_to_width(&truncate_to_width(&num_label, rest_w, ""), rest_w);
                let _ = write!(
                    out,
                    "{}{}{}{}{}{}",
                    BG_TAB_HOVER, DIM, FG_ACCENT, marker, FG_MUTED, body
                );
            } else if tab.active {
                let marker = if inner_cols >= 4 { "▌" } else { "" };
                let rest_w = inner_cols.saturating_sub(display_width(marker));
                let body = center_to_width(&truncate_to_width(&num_label, rest_w, ""), rest_w);
                let _ = write!(
                    out,
                    "{}{}{}{}{}{}",
                    BG_TAB_ACTIVE, FG_ACCENT, marker, BOLD, FG_BRIGHT, body
                );
            } else {
                let bg = if hovered_row { BG_TAB_HOVER } else { "" };
                let fg = if !bell_mark.is_empty() {
                    FG_BELL
                } else if hovered_row {
                    FG_BRIGHT
                } else {
                    FG_TEXT
                };
                let body = center_to_width(
                    &truncate_to_width(&num_label, inner_cols, ""),
                    inner_cols,
                );
                let _ = write!(out, "{}{}{}", bg, fg, body);
            }
            return None;
        }

        if let Some(moving_up) = drag_drop_up {
            let marker = if inner_cols >= 6 {
                if moving_up { "▲ " } else { "▼ " }
            } else if moving_up {
                "▲"
            } else {
                "▼"
            };
            let marker_w = display_width(marker);
            let body = format!("{tab_num}: {}", tab.name);
            let text_budget = inner_cols.saturating_sub(marker_w);
            let truncated = truncate_to_width(&body, text_budget, &self.ellipsis);
            let padded_body = pad_to_width(&truncated, text_budget);
            let _ = write!(
                out,
                "{}{}{}{}{}{}",
                BG_BTN_ACTIVE, FG_ACCENT, marker, BOLD, FG_BRIGHT, padded_body
            );
            return None;
        }

        if is_drag_source {
            let marker = if inner_cols >= 6 { "↕ " } else { "↕" };
            let marker_w = display_width(marker);
            let body = format!("{tab_num}: {}", tab.name);
            let text_budget = inner_cols.saturating_sub(marker_w);
            let truncated = truncate_to_width(&body, text_budget, &self.ellipsis);
            let padded_body = pad_to_width(&truncated, text_budget);
            let _ = write!(
                out,
                "{}{}{}{}{}{}",
                BG_TAB_HOVER, DIM, FG_ACCENT, marker, FG_MUTED, padded_body
            );
            return None;
        }

        if tab.active {
            let show_close = close_end_col > close_start_col;
            let close_str = if show_close { "[x]" } else { "" };
            let close_w = close_str.len();
            let right_gap = usize::from(show_close);

            let marker = if inner_cols >= 6 { "▌ " } else { ">" };
            let marker_w = display_width(marker);
            let num_prefix = format!("{tab_num}: ");
            let body = if bell_mark.is_empty() {
                format!("{num_prefix}{}", tab.name)
            } else {
                format!("{num_prefix}{bell_mark}{}", tab.name)
            };

            let text_budget = inner_cols.saturating_sub(marker_w + close_w + right_gap);
            let truncated = truncate_to_width(&body, text_budget, &self.ellipsis);
            let padded_body = pad_to_width(&truncated, text_budget);

            let _ = write!(out, "{}{}{}", BG_TAB_ACTIVE, FG_ACCENT, marker);
            let _ = write!(
                out,
                "{}{}{}{}",
                BG_TAB_ACTIVE, BOLD, FG_BRIGHT, padded_body
            );

            if show_close {
                let hover_close =
                    hovered_col.is_some_and(|c| c >= close_start_col && c < close_end_col);
                if hover_close {
                    let _ = write!(
                        out,
                        "{}{}{}{}",
                        BG_CLOSE_HOVER, BOLD, FG_BRIGHT, close_str
                    );
                } else {
                    let _ = write!(out, "{}{}{}", BG_TAB_ACTIVE, FG_TEXT, close_str);
                }
                if right_gap > 0 {
                    let _ = write!(out, "{} ", BG_TAB_ACTIVE);
                }
            }
        } else {
            let bg = if hovered_row { BG_TAB_HOVER } else { "" };
            let prefix = if inner_cols >= 6 { "  " } else { " " };
            let prefix_w = display_width(prefix);
            let num_str = format!("{tab_num}: ");
            let num_w = display_width(&num_str);
            let bell_w = display_width(bell_mark);
            let name_budget = inner_cols.saturating_sub(prefix_w + num_w + bell_w + 1);
            let name_str = truncate_to_width(&tab.name, name_budget, &self.ellipsis);

            let used = prefix_w + num_w + bell_w + display_width(&name_str);
            let pad = inner_cols.saturating_sub(used);

            let num_fg = if hovered_row { FG_ACCENT } else { FG_MUTED };
            let text_fg = if hovered_row { FG_BRIGHT } else { FG_TEXT };

            let _ = write!(out, "{}{}{}{}", bg, num_fg, prefix, num_str);
            if !bell_mark.is_empty() {
                let _ = write!(out, "{}{}{}", bg, FG_BELL, bell_mark);
            }
            let _ = write!(out, "{}{}{}{}", bg, text_fg, name_str, " ".repeat(pad));
        }
        None
    }

    fn write_dormant_header_row(
        &self,
        out: &mut String,
        inner_cols: usize,
        count: usize,
        compact: bool,
    ) {
        if inner_cols < 4 {
            let _ = write!(out, "{}{}", FG_BORDER, "─".repeat(inner_cols));
            return;
        }
        if compact {
            let label = " z ";
            let label_w = display_width(label);
            let rem = inner_cols.saturating_sub(label_w);
            let left = rem / 2;
            let right = rem - left;
            let _ = write!(
                out,
                "{}{}{}{}{}{}{}{}",
                FG_BORDER,
                "─".repeat(left),
                DIM,
                FG_MUTED,
                label,
                RESET,
                FG_BORDER,
                "─".repeat(right)
            );
            return;
        }
        let raw_label = format!(" Saved ({count}) ");
        let fit = truncate_to_width(&raw_label, inner_cols.saturating_sub(2), &self.ellipsis);
        let fit_w = display_width(&fit);
        let right = inner_cols.saturating_sub(1 + fit_w);
        let _ = write!(
            out,
            "{}─{}{}{}{}{}{}",
            FG_BORDER,
            DIM,
            FG_MUTED,
            fit,
            RESET,
            FG_BORDER,
            "─".repeat(right)
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn write_dormant_tab_row(
        &self,
        out: &mut String,
        row_idx: usize,
        inner_cols: usize,
        dormant_idx: usize,
        close_start_col: usize,
        close_end_col: usize,
        compact: bool,
        hover: Option<(usize, usize)>,
    ) {
        let Some(saved) = self.dormant_tabs.get(dormant_idx) else {
            out.push_str(&" ".repeat(inner_cols));
            return;
        };

        let hovered_col = hover.filter(|(r, _)| *r == row_idx).map(|(_, c)| c);
        let hovered_row = hovered_col.is_some();

        if compact {
            let label = format!("z{}", dormant_idx + 1);
            let body = center_to_width(&truncate_to_width(&label, inner_cols, ""), inner_cols);
            if hovered_row {
                let _ = write!(out, "{}{}{}", BG_TAB_HOVER, FG_TEXT, body);
            } else {
                let _ = write!(out, "{}{}{}", DIM, FG_MUTED, body);
            }
            return;
        }

        let show_close = close_end_col > close_start_col;
        let close_str = if show_close { "[x]" } else { "" };
        let close_w = close_str.len();
        let right_gap = usize::from(show_close);

        let prefix = if inner_cols >= 6 { "  z " } else { "z " };
        let prefix_w = display_width(prefix);
        let name_budget = inner_cols.saturating_sub(prefix_w + close_w + right_gap);
        let display_label = dormant_display_label(saved, &self.profiles);
        let name_str = truncate_to_width(&display_label, name_budget, &self.ellipsis);
        let padded_name = pad_to_width(&name_str, name_budget);

        let bg = if hovered_row { BG_TAB_HOVER } else { "" };
        if hovered_row {
            let _ = write!(
                out,
                "{}{}{}{}{}",
                bg, FG_ACCENT, prefix, FG_TEXT, padded_name
            );
        } else {
            let _ = write!(out, "{}{}{}{}", DIM, FG_MUTED, prefix, padded_name);
        }

        if show_close {
            let hover_close =
                hovered_col.is_some_and(|c| c >= close_start_col && c < close_end_col);
            if hover_close {
                let _ = write!(
                    out,
                    "{}{}{}{}{}",
                    RESET, BG_CLOSE_HOVER, BOLD, FG_BRIGHT, close_str
                );
            } else if hovered_row {
                let _ = write!(out, "{}{}{}{}", RESET, BG_TAB_HOVER, FG_MUTED, close_str);
            } else {
                let _ = write!(out, "{}{}{}", DIM, FG_MUTED, close_str);
            }
            if right_gap > 0 {
                let _ = write!(out, "{}{} ", RESET, bg);
            }
        }
    }
}

impl ZellijSharedPlugin for VerticalTabsPlugin {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        if !configuration.is_empty() && configuration.get("role").map(String::as_str) != Some("slim")
        {
            self.apply_configuration(configuration);
        }
        self.ensure_initialized();

        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
        ]);

        subscribe(&[
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::CwdChanged,
            EventType::Timer,
            EventType::BeforeClose,
            EventType::Mouse,
            EventType::Key,
            EventType::PastedText,
            EventType::PermissionRequestResult,
        ]);
    }

    fn slot_added(&mut self, slot: Slot) {
        self.ensure_initialized();
        let role = match slot
            .configuration
            .get("role")
            .map(|r| r.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("slim") => SlotRole::Slim,
            Some("narrow") => SlotRole::Narrow,
            Some("medium") => SlotRole::Medium,
            _ => SlotRole::Main,
        };

        let base_percent = slot
            .configuration
            .get("base_percent")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&p| (MIN_SIDEBAR_PERCENT..=MAX_SIDEBAR_PERCENT).contains(&p))
            .unwrap_or(BASE_SIDEBAR_PERCENT);

        if role == SlotRole::Main {
            let has_profile_cfg = slot
                .configuration
                .keys()
                .any(|k| k.starts_with("profile_") || k == "profiles");
            if !self.config_loaded || has_profile_cfg {
                self.apply_configuration(slot.configuration.clone());
            }
        }

        self.slots
            .insert(slot.id, SlotState::new_with_base(role, base_percent));
        self.sync_slot_collapsed(slot.id);
        if self.permissions_granted {
            host_set_selectable_slot(slot.id, false);
        }
    }

    fn slot_removed(&mut self, slot_id: SlotId) {
        self.slots.remove(&slot_id);
        self.slot_to_tab_id.remove(&slot_id);
        if self.pending_master_resize_slot == Some(slot_id) {
            self.pending_master_resize_slot = None;
        }
        if self.renaming.as_ref().is_some_and(|r| r.slot_id == slot_id) {
            self.renaming = None;
        }
    }

    fn pipe(&mut self, pipe_message: PipeMessage, _context: EventContext) -> RenderResponse {
        if !self.permissions_granted {
            return RenderResponse::Nothing;
        }
        if let PipeSource::Cli(ref pipe_id) = pipe_message.source {
            unblock_cli_pipe_input(pipe_id);
        }
        match pipe_message.name.as_str() {
            "vtabs_toggle" => {
                self.set_collapsed(!self.collapsed);
                RenderResponse::All
            }
            "vtabs_collapse" => {
                self.set_collapsed(true);
                RenderResponse::All
            }
            "vtabs_expand" => {
                self.set_collapsed(false);
                RenderResponse::All
            }
            "vtabs_grow" => {
                if self.collapsed {
                    self.set_collapsed(false);
                }
                if let Some(slot_id) = self.active_visible_slot_id() {
                    self.grow_all_main_slots(slot_id);
                }
                RenderResponse::All
            }
            "vtabs_shrink" => {
                if !self.collapsed {
                    if let Some(slot_id) = self.active_visible_slot_id() {
                        self.shrink_all_main_slots(slot_id);
                    }
                }
                RenderResponse::All
            }
            "vtabs_new_tab" => {
                let default_idx = self.default_profile_idx;
                self.open_profile_tab(default_idx);
                RenderResponse::All
            }
            "vtabs_rename_active" => {
                if !self.collapsed {
                    if let (Some(slot_id), Some(active_idx)) =
                        (self.active_visible_slot_id(), self.active_tab_index())
                    {
                        if self.start_rename(slot_id, active_idx) {
                            return RenderResponse::All;
                        }
                    }
                }
                RenderResponse::Nothing
            }
            "vtabs_save" => {
                self.refresh_all_live_cwds();
                eprintln!(
                    "vertical-tabs: vtabs_save perms={} loaded={} tabs={} dormant={} layout={}",
                    self.permissions_granted,
                    self.state_loaded,
                    self.tabs.len(),
                    self.dormant_tabs.len(),
                    self.state_layout_name
                );
                self.persist_state_force();
                RenderResponse::Nothing
            }
            "vtabs_wake_first" => {
                self.maybe_load_persisted_state(true);
                eprintln!(
                    "vertical-tabs: vtabs_wake_first tabs={} dormant={}",
                    self.tabs.len(),
                    self.dormant_tabs.len()
                );
                if self.wake_dormant_tab(0) {
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            "vtabs_dismiss_first" => {
                self.maybe_load_persisted_state(true);
                eprintln!(
                    "vertical-tabs: vtabs_dismiss_first tabs={} dormant={}",
                    self.tabs.len(),
                    self.dormant_tabs.len()
                );
                if self.dismiss_dormant_tab(0) {
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            "vtabs_move_tab" => {
                // Payload format: "pos:<from_pos>:<to_pos>" or "<tab_id>:<to_pos>"
                if let Some(payload) = pipe_message.payload.as_deref() {
                    let parts: Vec<&str> = payload.trim().split(':').collect();
                    let moved = match parts.as_slice() {
                        ["pos", from_s, to_s] => {
                            if let (Ok(from_idx), Ok(to_idx)) =
                                (from_s.parse::<usize>(), to_s.parse::<usize>())
                            {
                                self.tabs
                                    .get(from_idx)
                                    .map(|t| t.tab_id)
                                    .is_some_and(|id| self.move_tab_to_position(id, to_idx))
                            } else {
                                false
                            }
                        }
                        [id_s, to_s] => {
                            if let (Ok(tab_id), Ok(to_pos)) =
                                (id_s.parse::<usize>(), to_s.parse::<usize>())
                            {
                                self.move_tab_to_position(tab_id, to_pos)
                            } else {
                                false
                            }
                        }
                        _ => false,
                    };
                    if moved {
                        return RenderResponse::All;
                    }
                }
                RenderResponse::Nothing
            }
            _ => RenderResponse::Nothing,
        }
    }

    fn update(&mut self, event: Event, context: EventContext) -> RenderResponse {
        self.ensure_initialized();
        match event {
            Event::PermissionRequestResult(status) => match status {
                PermissionStatus::Granted => {
                    self.permissions_granted = true;
                    self.discover_self_location_if_needed();
                    self.sync_all_slots_collapsed();
                    self.sync_all_slots_unselectable();
                    move_focus(Direction::Right);
                    self.apply_cached_pane_manifest();
                    self.refresh_all_live_cwds();
                    self.maybe_load_persisted_state(false);
                    self.arm_cwd_poll_timer_if_needed();
                    RenderResponse::All
                }
                PermissionStatus::Denied => {
                    self.permissions_granted = false;
                    RenderResponse::All
                }
            },
            Event::TabUpdate(tab_info) => {
                let previous_tab_ids: BTreeSet<usize> =
                    self.tabs.iter().map(|t| t.tab_id).collect();
                let new_active_id = tab_info.iter().find(|t| t.active).map(|t| t.tab_id);
                let active_changed = new_active_id != self.last_active_tab_id;
                let count_changed = tab_info.len() != self.tabs.len();

                self.sync_tabs_with_custom_order(tab_info);
                self.last_active_tab_id = new_active_id;
                self.reconcile_live_tabs(&previous_tab_ids);

                // Detect terminal window width change: Zellij resets panes back to their KDL
                // `base_percent` on resize (deferred for inactive tabs until activation), so clear
                // stale sync guards and bump the sync epoch to self-heal every tab cleanly.
                if self.has_known_screen_cols() {
                    let current_screen = self.screen_cols();
                    if self.last_known_screen_cols != Some(current_screen) {
                        let had_prev = self.last_known_screen_cols.is_some();
                        self.last_known_screen_cols = Some(current_screen);
                        if had_prev {
                            self.width_sync_epoch = self.width_sync_epoch.saturating_add(1);
                            self.pending_master_resize_slot = None;
                            for slot in self.slots.values_mut() {
                                if slot.role == SlotRole::Main {
                                    slot.reset_sync_tracking();
                                    slot.synced_width_epoch = 0;
                                }
                            }
                        }
                    }
                }

                if !self.permissions_granted {
                    self.permissions_granted = true;
                    self.discover_self_location_if_needed();
                    self.sync_all_slots_collapsed();
                    self.sync_all_slots_unselectable();
                }

                self.apply_cached_pane_manifest();
                self.maybe_load_persisted_state(false);
                self.arm_cwd_poll_timer_if_needed();
                if count_changed {
                    self.persist_state_if_ready();
                } else {
                    self.state_dirty = true;
                }

                if let Some(mut drag) = self.tab_drag.take() {
                    if let Some(found_idx) = self
                        .tabs
                        .iter()
                        .position(|t| t.tab_id == drag.source_tab_id)
                    {
                        let max_idx = self.tabs.len().saturating_sub(1);
                        drag.source_position = found_idx;
                        drag.target_position = drag.target_position.min(max_idx);
                        self.tab_drag = Some(drag);
                    }
                }

                if active_changed || count_changed {
                    self.ensure_active_visible_for_any_slot();
                }
                RenderResponse::All
            }
            Event::PaneUpdate(manifest) => {
                let meta_changed = self.handle_pane_update(manifest);
                let loaded = self.maybe_load_persisted_state(false);
                if meta_changed || loaded {
                    self.state_dirty = true;
                }
                if loaded {
                    self.persist_state_if_ready();
                    self.ensure_active_visible_for_any_slot();
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            Event::CwdChanged(pane_id, cwd, _) => {
                if self.handle_cwd_changed(pane_id, cwd) {
                    self.state_dirty = true;
                }
                RenderResponse::Nothing
            }
            Event::Timer(_) => {
                self.cwd_timer_armed = false;
                let cwd_changed = self.refresh_all_live_cwds();
                if cwd_changed || self.state_dirty {
                    self.persist_state_if_ready();
                }
                self.arm_cwd_poll_timer_if_needed();
                RenderResponse::Nothing
            }
            Event::BeforeClose => {
                self.refresh_all_live_cwds();
                self.persist_state_if_ready();
                RenderResponse::Nothing
            }
            Event::Mouse(mouse) => {
                let Some(slot_id) = context.slot_id else {
                    return RenderResponse::Nothing;
                };
                self.handle_mouse(slot_id, mouse)
            }
            Event::Key(key) => self.handle_key(key),
            Event::PastedText(text) => self.handle_pasted_text(text),
            _ => RenderResponse::Nothing,
        }
    }

    fn render(&mut self, rows: usize, cols: usize, slot_id: SlotId, _client_id: ClientId) {
        self.ensure_initialized();
        let screen_cols = self.screen_cols();
        let min_step_sample = (estimate_resize_step(screen_cols) / 2).max(2);
        let is_master_pending = self.pending_master_resize_slot == Some(slot_id);
        let (role, hover, dims_changed, prev_cols) = {
            let slot = self
                .slots
                .entry(slot_id)
                .or_insert_with(|| SlotState::new(SlotRole::Main));
            let prev_cols = slot.cols;
            let dims_changed = rows != slot.rows || cols != slot.cols;
            slot.rows = rows;
            slot.cols = cols;

            if prev_cols > 0 && cols > 0 && cols != prev_cols && is_master_pending {
                let delta = cols.abs_diff(prev_cols);
                if delta >= min_step_sample {
                    slot.observed_step_cols = Some(delta);
                }
            }
            (slot.role, slot.hover, dims_changed, prev_cols)
        };

        if role == SlotRole::Main {
            if self.pending_master_resize_slot == Some(slot_id) && cols > 0 && cols != prev_cols {
                self.pending_master_resize_slot = None;
                self.record_shared_main_width(cols);
            }
            if !self.maybe_fit_initial_width(slot_id, cols) {
                self.maybe_sync_slot_to_shared_width(slot_id, cols);
            }
        }

        let compact = role == SlotRole::Slim;
        if dims_changed {
            self.ensure_active_visible(rows, cols, compact);
        } else {
            let plan = self.compute_layout(rows, cols, compact);
            self.scroll_offset =
                clamp_scroll_offset(self.list_entry_count(), plan.list_rows, self.scroll_offset);
        }

        let (frame, cursor_pos) =
            self.render_frame_and_cursor_for_slot(Some(slot_id), rows, cols, role, hover);

        // IMPORTANT: All host plugin commands (such as `show_cursor`) use WASI stdout,
        // so they MUST run BEFORE `print!("{frame}")`! Calling `show_cursor` after
        // `print!("{frame}")` causes Zellij to consume the rendered ANSI frame as
        // command bytes, turning the entire sidebar pane black.
        let wants_cursor = self
            .renaming
            .as_ref()
            .is_some_and(|rename| rename.slot_id == slot_id);
        let was_cursor_visible = self
            .slots
            .get(&slot_id)
            .is_some_and(|s| s.cursor_visible);
        if wants_cursor {
            host_show_cursor(cursor_pos);
            if let Some(slot) = self.slots.get_mut(&slot_id) {
                slot.cursor_visible = cursor_pos.is_some();
            }
        } else if was_cursor_visible {
            host_show_cursor(None);
            if let Some(slot) = self.slots.get_mut(&slot_id) {
                slot.cursor_visible = false;
            }
        }

        print!("{frame}");
    }
}

fn host_switch_tab_to(tab_idx: u32) {
    #[cfg(target_arch = "wasm32")]
    {
        switch_tab_to(tab_idx);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = tab_idx;
    }
}

fn host_resize_pane_with_id(strategy: ResizeStrategy, pane_id: PaneId) {
    #[cfg(target_arch = "wasm32")]
    {
        resize_pane_with_id(strategy, pane_id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (strategy, pane_id);
    }
}

fn host_show_cursor(cursor_pos: Option<(usize, usize)>) {
    #[cfg(target_arch = "wasm32")]
    {
        show_cursor(cursor_pos);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = cursor_pos;
    }
}

fn host_set_timeout(secs: f64) {
    #[cfg(target_arch = "wasm32")]
    {
        set_timeout(secs);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = secs;
    }
}

fn host_get_pane_info(pane_id: PaneId) -> Option<PaneInfo> {
    #[cfg(target_arch = "wasm32")]
    {
        get_pane_info(pane_id)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = pane_id;
        None
    }
}

fn host_set_selectable_slot(slot_id: SlotId, selectable: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = set_selectable_slot(slot_id, selectable);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (slot_id, selectable);
    }
}

fn host_set_collapsed_slot(slot_id: SlotId, collapsed: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = set_collapsed_slot(slot_id, collapsed);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (slot_id, collapsed);
    }
}

fn host_save_layout(layout_name: &str, layout_kdl: &str, overwrite: bool) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        save_layout(layout_name, layout_kdl, overwrite)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (layout_name, layout_kdl, overwrite);
        Ok(())
    }
}

fn host_dump_layout(layout_name: &str) -> Result<String, String> {
    #[cfg(target_arch = "wasm32")]
    {
        dump_layout(layout_name)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = layout_name;
        Err("not running in wasm".to_string())
    }
}

fn host_get_pane_cwd(pane_id: PaneId) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        get_pane_cwd(pane_id)
            .ok()
            .map(|p| normalize_cwd_path(&p.to_string_lossy()))
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = pane_id;
        None
    }
}

fn host_new_tabs_with_layout(layout_kdl: &str) -> Vec<usize> {
    #[cfg(target_arch = "wasm32")]
    {
        new_tabs_with_layout(layout_kdl)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = layout_kdl;
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Configuration & Profile Parsing
// ---------------------------------------------------------------------------

fn default_profiles() -> Vec<Profile> {
    vec![
        Profile::new("PowerShell", "powershell.exe", vec![]),
        Profile::new("WSL (Ubuntu)", "wsl.exe", vec![]),
        Profile::new("CMD", "cmd.exe", vec![]),
    ]
}

fn parse_profiles(config: &BTreeMap<String, String>) -> Vec<Profile> {
    let mut indexed: Vec<(usize, Profile)> = Vec::new();

    for (key, value) in config {
        if let Some(suffix) = key.strip_prefix("profile_") {
            if let Ok(index) = suffix.parse::<usize>() {
                if let Some(profile) = parse_profile_spec(value) {
                    indexed.push((index, profile));
                }
            }
        }
    }

    if !indexed.is_empty() {
        indexed.sort_by_key(|(idx, _)| *idx);
        return indexed.into_iter().map(|(_, p)| p).collect();
    }

    if let Some(raw_list) = config.get("profiles") {
        let mut parsed = Vec::new();
        for entry in raw_list.split(';') {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                continue;
            }
            let normalized = if trimmed.contains('|') {
                trimmed.to_string()
            } else if let Some((name, cmd)) = trimmed.split_once('=') {
                format!("{name}|{cmd}")
            } else {
                continue;
            };
            if let Some(profile) = parse_profile_spec(&normalized) {
                parsed.push(profile);
            }
        }
        if !parsed.is_empty() {
            return parsed;
        }
    }

    default_profiles()
}

fn parse_profile_spec(spec: &str) -> Option<Profile> {
    let mut parts = spec.split('|').map(|s| s.trim());
    let name = parts.next()?.to_string();
    let command = parts.next()?.to_string();
    if name.is_empty() || command.is_empty() {
        return None;
    }
    let args: Vec<String> = parts
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    Some(Profile::new(name, command, args))
}

fn resolve_default_profile_index(spec: Option<&str>, profiles: &[Profile]) -> usize {
    let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    if let Ok(one_based) = spec.parse::<usize>() {
        if one_based >= 1 && one_based <= profiles.len() {
            return one_based - 1;
        }
    }
    profiles
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(spec))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Dynamic KDL Layout Generation (New Tab with Dual Main + Slim Slots)
// ---------------------------------------------------------------------------

fn normalize_plugin_location(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix("file:") {
        let slashes = rest.replace('\\', "/");
        let without_leading = slashes.trim_start_matches('/');
        if is_windows_drive_path(without_leading) || without_leading.starts_with('~') {
            return format!("file:{without_leading}");
        }
        return format!("file:{slashes}");
    }
    trimmed.to_string()
}

fn is_concrete_plugin_location(loc: &str) -> bool {
    !loc.is_empty() && !loc.starts_with("file:~")
}

fn extract_plugin_location_from_pane_info(pane: &PaneInfo) -> Option<String> {
    if let Some(url) = pane.plugin_url.as_deref() {
        let norm = normalize_plugin_location(url);
        if is_concrete_plugin_location(&norm) {
            return Some(norm);
        }
    }
    let title = pane.title.trim();
    if title.starts_with("file:") && title.to_ascii_lowercase().ends_with(".wasm") {
        let norm = normalize_plugin_location(title);
        if is_concrete_plugin_location(&norm) {
            return Some(norm);
        }
    }
    None
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn escape_kdl_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn is_valid_kdl_config_key(key: &str) -> bool {
    const RESERVED: &[&str] = &[
        "location",
        "path",
        "_allow_exec_host_cmd",
        "caller_cwd",
        "hold_on_close",
        "hold_on_start",
        "cwd",
        "name",
        "direction",
        "floating",
        "move_to_focused_tab",
        "launch_new",
        "payload",
        "skip_cache",
        "title",
        "in_place",
        "skip_plugin_cache",
    ];
    if key.is_empty() || RESERVED.contains(&key) {
        return false;
    }
    key.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn format_plugin_block(
    plugin_location: &str,
    plugin_config: &BTreeMap<String, String>,
    indent: &str,
) -> String {
    let escaped_location = escape_kdl_string(&normalize_plugin_location(plugin_location));
    let mut config_lines = String::new();
    for (k, v) in plugin_config {
        if is_valid_kdl_config_key(k) {
            let _ = writeln!(
                config_lines,
                "{indent}    {k} \"{}\"",
                escape_kdl_string(v)
            );
        }
    }
    if config_lines.is_empty() {
        format!("{indent}plugin location=\"{escaped_location}\"")
    } else {
        format!(
            "{indent}plugin location=\"{escaped_location}\" {{\n{config_lines}{indent}}}"
        )
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn build_new_tab_layout(
    profile: &Profile,
    plugin_location: &str,
    sidebar_percent: usize,
    plugin_config: &BTreeMap<String, String>,
) -> String {
    build_tab_layout_with_cwd(
        &profile.name,
        &profile.command,
        &profile.args,
        None,
        plugin_location,
        sidebar_percent,
        plugin_config,
    )
}

fn build_tab_layout_with_cwd(
    tab_name: &str,
    command: &str,
    args: &[String],
    cwd: Option<&str>,
    plugin_location: &str,
    sidebar_percent: usize,
    plugin_config: &BTreeMap<String, String>,
) -> String {
    let pct = sidebar_percent.clamp(MIN_SIDEBAR_PERCENT, MAX_SIDEBAR_PERCENT);
    let escaped_tab_name = escape_kdl_string(tab_name);
    let escaped_command = escape_kdl_string(command);
    let cwd_attr = cwd
        .map(normalize_cwd_path)
        .filter(|c| !c.is_empty())
        .map(|c| format!(" cwd=\"{}\"", escape_kdl_string(&c)))
        .unwrap_or_default();

    let mut slim_cfg = BTreeMap::new();
    slim_cfg.insert("role".to_string(), "slim".to_string());
    let slim_block = format_plugin_block(plugin_location, &slim_cfg, "                ");

    let mut narrow_cfg = BTreeMap::new();
    narrow_cfg.insert("role".to_string(), "narrow".to_string());
    let narrow_block = format_plugin_block(plugin_location, &narrow_cfg, "                ");

    let mut medium_cfg = BTreeMap::new();
    medium_cfg.insert("role".to_string(), "medium".to_string());
    let medium_block = format_plugin_block(plugin_location, &medium_cfg, "                ");

    let mut main_cfg = plugin_config.clone();
    main_cfg.insert("role".to_string(), "main".to_string());
    let main_block = format_plugin_block(plugin_location, &main_cfg, "                ");

    let effective_args = effective_launch_args(command, args);
    let terminal_pane = if effective_args.is_empty() {
        format!(
            "            pane command=\"{escaped_command}\"{cwd_attr} close_on_exit=true focus=true"
        )
    } else {
        let escaped_args: Vec<String> = effective_args
            .iter()
            .map(|a| format!("\"{}\"", escape_kdl_string(a)))
            .collect();
        format!(
            "            pane command=\"{escaped_command}\"{cwd_attr} close_on_exit=true focus=true {{\n                args {}\n            }}",
            escaped_args.join(" ")
        )
    };

    format!(
        "layout {{\n    tab name=\"{escaped_tab_name}\" focus=true {{\n        pane split_direction=\"vertical\" {{\n            pane size={SLIM_SIDEBAR_WIDTH} borderless=true {{\n{slim_block}\n            }}\n            pane size={NARROW_SIDEBAR_WIDTH} borderless=true {{\n{narrow_block}\n            }}\n            pane size={MEDIUM_SIDEBAR_WIDTH} borderless=true {{\n{medium_block}\n            }}\n            pane size=\"{pct}%\" borderless=true {{\n{main_block}\n            }}\n{terminal_pane}\n        }}\n    }}\n}}\n"
    )
}

// ---------------------------------------------------------------------------
// Persisted Tab State Serialization / Parsing & Metadata Helpers
// ---------------------------------------------------------------------------

fn sanitize_layout_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    if trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn normalize_cwd_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let stripped = if let Some(unc_rest) = trimmed
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| trimmed.strip_prefix("//?/UNC/"))
    {
        format!("//{}", unc_rest.replace('\\', "/"))
    } else if let Some(rest) = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
    {
        rest.replace('\\', "/")
    } else {
        trimmed.replace('\\', "/")
    };

    // Strip trailing slashes except drive root like "C:/" or "/"
    let mut out = stripped;
    while out.len() > 1 && out.ends_with('/') {
        let bytes = out.as_bytes();
        if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            break;
        }
        out.pop();
    }
    out
}

fn is_powershell_command(command: &str) -> bool {
    matches!(command_basename_key(command).as_str(), "powershell" | "pwsh")
}

fn is_wsl_command(command: &str) -> bool {
    command_basename_key(command) == "wsl"
}

/// Resolves the effective `(launch_args, launch_cwd)` for a newly created profile tab
/// (`[ + New ]` or `[ v ]` dropdown), preventing Zellij from inheriting the active pane's CWD
/// when `NewTabCwdMode::Home` (the default) is active:
/// - PowerShell / CMD / Windows shells -> `cwd="~"` (Zellij expands `~` to Windows `%USERPROFILE%`)
/// - WSL (`wsl.exe`) -> adds `--cd ~` (unless the user already passed `--cd`/`-e`/`--exec`/`--`)
///   so WSL opens directly in the Linux home directory (`/home/<user>`) instead of `/mnt/c/...`.
fn resolve_new_profile_launch(
    command: &str,
    args: &[String],
    mode: &NewTabCwdMode,
) -> (Vec<String>, Option<String>) {
    match mode {
        NewTabCwdMode::Home => {
            let mut launch_args = args.to_vec();
            if is_wsl_command(command) {
                let has_explicit_cd_or_exec = launch_args.iter().any(|a| {
                    matches!(a.as_str(), "--cd" | "-e" | "--exec" | "--")
                        || a.starts_with("--cd=")
                });
                if !has_explicit_cd_or_exec {
                    launch_args.push("--cd".to_string());
                    launch_args.push("~".to_string());
                }
            }
            (launch_args, Some("~".to_string()))
        }
        NewTabCwdMode::Inherit => (args.to_vec(), None),
        NewTabCwdMode::Fixed(path) => (args.to_vec(), Some(path.clone())),
    }
}

/// Injects a lightweight prompt wrapper for default PowerShell launches so `cd` (`Set-Location`)
/// updates the Win32 process CWD (`[Environment]::CurrentDirectory`), allowing Zellij's native
/// `get_pane_cwd` to track directory changes accurately without needing any extra permissions.
fn effective_launch_args(command: &str, args: &[String]) -> Vec<String> {
    if args.is_empty() && is_powershell_command(command) {
        vec![
            "-NoExit".to_string(),
            "-Command".to_string(),
            POWERSHELL_CWD_SYNC_SCRIPT.to_string(),
        ]
    } else {
        args.to_vec()
    }
}

fn strip_internal_cwd_hook_args(args: &[String]) -> Vec<String> {
    if args.iter().any(|a| a.contains(POWERSHELL_CWD_SYNC_MARKER)) {
        return Vec::new();
    }
    if args.len() == 2 && args[0] == "--cd" && args[1] == "~" {
        return Vec::new();
    }
    args.to_vec()
}

fn command_basename_key(cmd: &str) -> String {
    let normalized = cmd.trim().replace('\\', "/");
    let base = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

fn commands_equivalent(a: &str, b: &str) -> bool {
    let ka = command_basename_key(a);
    let kb = command_basename_key(b);
    !ka.is_empty() && ka == kb
}

fn cwds_equivalent(a: &str, b: &str) -> bool {
    let na = normalize_cwd_path(a);
    let nb = normalize_cwd_path(b);
    !na.is_empty() && na.eq_ignore_ascii_case(&nb)
}

fn saved_tab_matches_live(saved: &SavedTab, live: &SavedTab) -> bool {
    if saved.name != live.name {
        return false;
    }
    if !commands_equivalent(&saved.command, &live.command) {
        return false;
    }
    match (&saved.cwd, &live.cwd) {
        (Some(sc), Some(lc)) => cwds_equivalent(sc, lc),
        (None, _) => true,
        (Some(_), None) => false,
    }
}

fn split_command_line(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';

    for ch in input.trim().chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn infer_command_and_args(
    pane: &PaneInfo,
    tab: &TabInfo,
    profiles: &[Profile],
    default_profile_idx: usize,
) -> (String, Vec<String>) {
    if let Some(ref raw_cmd) = pane.terminal_command {
        let tokens = split_command_line(raw_cmd);
        if let Some((first, rest)) = tokens.split_first() {
            if !first.is_empty() {
                let clean_args = if raw_cmd.contains(POWERSHELL_CWD_SYNC_MARKER) {
                    Vec::new()
                } else {
                    strip_internal_cwd_hook_args(rest)
                };
                return (first.clone(), clean_args);
            }
        }
    }

    if let Some(profile) = profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(tab.name.trim()))
    {
        return (profile.command.clone(), profile.args.clone());
    }

    let title_lower = pane.title.to_ascii_lowercase();
    if title_lower.contains("wsl") || title_lower.contains("ubuntu") {
        if let Some(profile) = profiles
            .iter()
            .find(|p| command_basename_key(&p.command) == "wsl")
        {
            return (profile.command.clone(), profile.args.clone());
        }
    } else if title_lower.contains("cmd.exe") || title_lower.contains("command prompt") {
        if let Some(profile) = profiles
            .iter()
            .find(|p| command_basename_key(&p.command) == "cmd")
        {
            return (profile.command.clone(), profile.args.clone());
        }
    }

    profiles
        .get(default_profile_idx)
        .or_else(|| profiles.first())
        .map(|p| (p.command.clone(), p.args.clone()))
        .unwrap_or_else(|| ("powershell.exe".to_string(), Vec::new()))
}

fn serialize_persisted_state_kdl(state: &PersistedState) -> String {
    let mut out = String::new();
    out.push_str("// vertical-tabs-state v1\n");
    if let Some(cols) = state.width_cols {
        let _ = writeln!(out, "// width_cols={cols}");
    }
    if let Some(pct) = state.width_percent {
        let _ = writeln!(out, "// width_percent={pct}");
    }
    if let Some(tier) = state.width_tier {
        let _ = writeln!(out, "// width_tier={}", tier.as_str());
    }
    if let Some(collapsed) = state.collapsed {
        let _ = writeln!(out, "// collapsed={collapsed}");
    }
    out.push_str("layout {\n");
    for tab in state.tabs.iter().take(MAX_SAVED_TABS) {
        let tab_name = if tab.name.trim().is_empty() {
            "Tab"
        } else {
            tab.name.as_str()
        };
        let cmd = if tab.command.trim().is_empty() {
            "powershell.exe"
        } else {
            tab.command.as_str()
        };
        let escaped_name = escape_kdl_string(tab_name);
        let escaped_cmd = escape_kdl_string(cmd);
        let cwd_attr = tab
            .cwd
            .as_deref()
            .map(normalize_cwd_path)
            .filter(|c| !c.is_empty())
            .map(|c| format!(" cwd=\"{}\"", escape_kdl_string(&c)))
            .unwrap_or_default();

        let _ = writeln!(out, "    tab name=\"{escaped_name}\" {{");
        let clean_args = strip_internal_cwd_hook_args(&tab.args);
        if clean_args.is_empty() {
            let _ = writeln!(out, "        pane command=\"{escaped_cmd}\"{cwd_attr}");
        } else {
            let escaped_args: Vec<String> = clean_args
                .iter()
                .map(|a| format!("\"{}\"", escape_kdl_string(a)))
                .collect();
            let _ = writeln!(out, "        pane command=\"{escaped_cmd}\"{cwd_attr} {{");
            let _ = writeln!(out, "            args {}", escaped_args.join(" "));
            let _ = writeln!(out, "        }}");
        }
        let _ = writeln!(out, "    }}");
    }
    out.push_str("}\n");
    out
}

fn parse_kdl_quoted_string_at(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if start >= bytes.len() || bytes[start] != b'"' {
        return None;
    }
    let mut i = start + 1;
    let mut raw = Vec::new();
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => {
                raw.push(bytes[i]);
                raw.push(bytes[i + 1]);
                i += 2;
            }
            b'"' => {
                let s = String::from_utf8(raw).ok()?;
                return Some((unescape_kdl_string(&s), i + 1));
            }
            b => {
                raw.push(b);
                i += 1;
            }
        }
    }
    None
}

fn unescape_kdl_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_kdl_attr(line: &str, attr_name: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let needle = format!("{attr_name}=\"");
    let needle_bytes = needle.as_bytes();
    let mut i = 0;
    let mut in_quotes = false;

    while i < bytes.len() {
        if in_quotes {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_quotes = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_quotes = true;
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(needle_bytes) {
            let boundary_ok =
                i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'{';
            if boundary_ok {
                let quote_start = i + attr_name.len() + 1;
                if let Some((val, _)) = parse_kdl_quoted_string_at(bytes, quote_start) {
                    return Some(val);
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_kdl_quoted_strings(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if let Some((val, next_i)) = parse_kdl_quoted_string_at(bytes, i) {
                out.push(val);
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn parse_persisted_state_kdl(kdl: &str) -> PersistedState {
    let mut state = PersistedState::default();
    let mut current_tab: Option<SavedTab> = None;

    for raw_line in kdl.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix("//") {
            let meta = comment.trim();
            if let Some(v) = meta.strip_prefix("width_cols=") {
                if let Ok(n) = v.trim().parse::<usize>() {
                    state.width_cols = Some(n);
                }
            } else if let Some(v) = meta.strip_prefix("width_percent=") {
                if let Ok(n) = v.trim().parse::<usize>() {
                    state.width_percent = Some(n);
                }
            } else if let Some(v) = meta.strip_prefix("width_tier=") {
                if let Some(tier) = SidebarTier::parse(v) {
                    state.width_tier = Some(tier);
                }
            } else if let Some(v) = meta.strip_prefix("collapsed=") {
                match v.trim() {
                    "true" => state.collapsed = Some(true),
                    "false" => state.collapsed = Some(false),
                    _ => {}
                }
            }
            continue;
        }

        if line.starts_with("tab ") || line == "tab {" || line.starts_with("tab\t") {
            if let Some(prev) = current_tab.take() {
                state.tabs.push(prev);
            }
            let name = extract_kdl_attr(line, "name").unwrap_or_else(|| "Tab".to_string());
            current_tab = Some(SavedTab {
                name,
                command: String::new(),
                args: Vec::new(),
                cwd: None,
            });
            continue;
        }

        if let Some(ref mut tab) = current_tab {
            if line.starts_with("pane ") || line == "pane" || line.starts_with("pane{") {
                if let Some(cmd) = extract_kdl_attr(line, "command") {
                    tab.command = cmd;
                }
                if let Some(cwd) = extract_kdl_attr(line, "cwd") {
                    let norm = normalize_cwd_path(&cwd);
                    if !norm.is_empty() {
                        tab.cwd = Some(norm);
                    }
                }
            } else if let Some(rest) = line
                .strip_prefix("args ")
                .or_else(|| line.strip_prefix("args\t"))
            {
                tab.args.extend(extract_kdl_quoted_strings(rest));
            }
        }
    }

    if let Some(last) = current_tab.take() {
        state.tabs.push(last);
    }

    if state.tabs.len() > MAX_SAVED_TABS {
        state.tabs.truncate(MAX_SAVED_TABS);
    }
    state
}

// ---------------------------------------------------------------------------
// Native Resize Step & Layout Geometry Helpers
// ---------------------------------------------------------------------------

fn estimate_resize_step(screen_cols: usize) -> usize {
    let effective = screen_cols.max(40);
    ((effective as f64) * 0.05).round().max(2.0) as usize
}

fn max_grid_steps() -> usize {
    (MAX_SIDEBAR_PERCENT.saturating_sub(BASE_SIDEBAR_PERCENT)) / RESIZE_STEP_PERCENT
}

fn steps_to_percent(steps: usize) -> usize {
    (BASE_SIDEBAR_PERCENT + steps.saturating_mul(RESIZE_STEP_PERCENT))
        .clamp(BASE_SIDEBAR_PERCENT, MAX_SIDEBAR_PERCENT)
}

fn snap_percent_to_steps(percent: usize) -> usize {
    if percent <= BASE_SIDEBAR_PERCENT {
        return 0;
    }
    ((percent - BASE_SIDEBAR_PERCENT + RESIZE_STEP_PERCENT / 2) / RESIZE_STEP_PERCENT)
        .min(max_grid_steps())
}

/// Maps an observed pane column width on a known `screen_cols` to the nearest 5%-grid step.
/// Uses unclamped proportional rounding so even narrow screens (e.g. 50 cols) distinguish steps cleanly.
fn nearest_steps_for_cols(cols: usize, screen_cols: usize) -> usize {
    if screen_cols == 0 {
        return 0;
    }
    let max_k = max_grid_steps();
    let mut best_k = 0usize;
    let mut best_diff = usize::MAX;
    for k in 0..=max_k {
        let pct = steps_to_percent(k);
        let expected = ((screen_cols.saturating_mul(pct) + 50) / 100).max(1);
        let diff = expected.abs_diff(cols);
        if diff < best_diff {
            best_diff = diff;
            best_k = k;
        }
    }
    best_k
}

fn min_usable_steps_for_screen(screen_cols: usize) -> usize {
    if screen_cols == 0 {
        return 0;
    }
    let max_k = max_grid_steps();
    for k in 0..=max_k {
        if percent_to_cols(steps_to_percent(k), screen_cols) >= MIN_EXPANDED_COLS {
            return k;
        }
    }
    max_k
}

fn max_steps_for_screen(screen_cols: usize) -> usize {
    let max_k = max_grid_steps();
    if screen_cols == 0 {
        return max_k;
    }
    let min_k = min_usable_steps_for_screen(screen_cols);
    let max_cols = ((screen_cols / 2).max(DEFAULT_SIDEBAR_WIDTH)).min(MAX_SIDEBAR_COLS);
    let mut best = min_k;
    for k in min_k..=max_k {
        if percent_to_cols(steps_to_percent(k), screen_cols) <= max_cols {
            best = k;
        } else {
            break;
        }
    }
    best
}

fn dormant_display_label(saved: &SavedTab, profiles: &[Profile]) -> String {
    let is_default_profile_name = profiles
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(saved.name.trim()));
    if is_default_profile_name {
        if let Some(ref cwd) = saved.cwd {
            let trimmed = cwd.trim_end_matches('/');
            if let Some(leaf) = trimmed.rsplit('/').next().filter(|s| !s.is_empty()) {
                return format!("{} ({leaf})", saved.name);
            }
        }
    }
    saved.name.clone()
}

fn width_to_percent(width_cols: usize, screen_cols: usize) -> usize {
    if screen_cols == 0 {
        return BASE_SIDEBAR_PERCENT;
    }
    let rounded = (width_cols.saturating_mul(100) + screen_cols / 2) / screen_cols;
    rounded.clamp(MIN_SIDEBAR_PERCENT, MAX_SIDEBAR_PERCENT)
}

fn percent_to_cols(percent: usize, screen_cols: usize) -> usize {
    if screen_cols == 0 {
        return DEFAULT_SIDEBAR_WIDTH;
    }
    ((screen_cols.saturating_mul(percent) + 50) / 100).max(MIN_SIDEBAR_COLS)
}

/// Zellij rejects native `Resize::Decrease` (-5%) when the resulting pane would drop below 5%
/// (or below ~5 columns). So a pane under ~10% of screen width cannot shrink further natively.
fn can_shrink_natively(cols: usize, screen_cols: usize) -> bool {
    if screen_cols == 0 {
        return cols > DEFAULT_SIDEBAR_WIDTH;
    }
    let pct = (cols.saturating_mul(100)) / screen_cols;
    pct >= MIN_NATIVE_SHRINK_PERCENT && cols > MIN_SIDEBAR_COLS + 4
}

#[cfg_attr(not(test), allow(dead_code))]
fn should_take_step_toward(current: usize, target: usize, step: usize) -> Option<Resize> {
    let step = step.max(1);
    if current > target {
        let next = current.saturating_sub(step);
        if next.abs_diff(target) < current.abs_diff(target) {
            return Some(Resize::Decrease);
        }
    } else if current < target {
        let next = current.saturating_add(step);
        if next.abs_diff(target) < current.abs_diff(target) {
            return Some(Resize::Increase);
        }
    }
    None
}

fn content_width(cols: usize) -> usize {
    if cols >= 2 {
        cols - 1
    } else {
        cols
    }
}

fn control_bar_layout(inner_cols: usize, is_slim: bool) -> ControlBarLayout {
    if is_slim {
        // Slim 7-col bar (inner_cols=6): centered "[>|]" (4 chars) at cols 1..5
        let btn_w = if inner_cols >= 4 {
            4
        } else {
            3usize.min(inner_cols)
        };
        let start = inner_cols.saturating_sub(btn_w) / 2;
        return ControlBarLayout {
            toggle_start: start,
            toggle_end: start + btn_w,
            shrink_start: 0,
            shrink_end: 0,
            grow_start: 0,
            grow_end: 0,
        };
    }

    if inner_cols >= 14 {
        // " [|<] ... [-] [+] " (fits cleanly at Medium 16 cols -> inner_cols=15 as well as Main)
        let grow_end = inner_cols - 1;
        let grow_start = grow_end - 3;
        let shrink_end = grow_start - 1;
        let shrink_start = shrink_end - 3;
        ControlBarLayout {
            toggle_start: 1,
            toggle_end: 5,
            shrink_start,
            shrink_end,
            grow_start,
            grow_end,
        }
    } else if inner_cols >= 13 {
        // " [|<] [-][+] "
        let grow_end = inner_cols - 1;
        let grow_start = grow_end - 3;
        let shrink_end = grow_start;
        let shrink_start = shrink_end - 3;
        ControlBarLayout {
            toggle_start: 1,
            toggle_end: 5,
            shrink_start,
            shrink_end,
            grow_start,
            grow_end,
        }
    } else if inner_cols >= 11 {
        // "[<] .. [-][+] "
        let grow_end = inner_cols - 1;
        let grow_start = grow_end - 3;
        let shrink_end = grow_start;
        let shrink_start = shrink_end - 3;
        ControlBarLayout {
            toggle_start: 0,
            toggle_end: 3,
            shrink_start,
            shrink_end,
            grow_start,
            grow_end,
        }
    } else if inner_cols >= 10 {
        // "[<] [-][+]" (all 3 buttons stay visible)
        ControlBarLayout {
            toggle_start: 0,
            toggle_end: 3,
            shrink_start: 4,
            shrink_end: 7,
            grow_start: 7,
            grow_end: 10,
        }
    } else if inner_cols >= 6 {
        // "[<][+]" — keep collapse AND grow so user can never get stuck
        let grow_end = inner_cols;
        let grow_start = grow_end - 3;
        ControlBarLayout {
            toggle_start: 0,
            toggle_end: 3,
            shrink_start: 0,
            shrink_end: 0,
            grow_start,
            grow_end,
        }
    } else {
        // Ultra-narrow safety net: always keep [+] to allow widening back out
        ControlBarLayout {
            toggle_start: 0,
            toggle_end: 0,
            shrink_start: 0,
            shrink_end: 0,
            grow_start: 0,
            grow_end: 3usize.min(inner_cols),
        }
    }
}

fn action_bar_dropdown_cols(inner_cols: usize) -> (usize, usize) {
    if inner_cols >= 16 {
        // "[ v ]" occupies inner_cols-6 .. inner_cols-1
        (inner_cols - 6, inner_cols - 1)
    } else if inner_cols >= 11 {
        // "[v]" occupies inner_cols-4 .. inner_cols-1
        (inner_cols - 4, inner_cols - 1)
    } else if inner_cols >= 6 {
        // "[+][v]" -> "[v]" at inner_cols-3 .. inner_cols
        (inner_cols - 3, inner_cols)
    } else {
        (inner_cols / 2, inner_cols)
    }
}

fn close_button_cols(inner_cols: usize) -> (usize, usize) {
    if inner_cols >= 12 {
        (inner_cols - 4, inner_cols - 1)
    } else {
        (0, 0)
    }
}

fn max_scroll_offset(total_tabs: usize, list_rows: usize) -> usize {
    if list_rows == 0 || total_tabs <= list_rows {
        return 0;
    }
    if list_rows == 1 {
        return total_tabs.saturating_sub(1);
    }
    total_tabs.saturating_sub(list_rows - 1)
}

fn clamp_scroll_offset(total_tabs: usize, list_rows: usize, scroll_offset: usize) -> usize {
    scroll_offset.min(max_scroll_offset(total_tabs, list_rows))
}

fn compute_tab_window(total_tabs: usize, list_rows: usize, raw_offset: usize) -> TabWindow {
    if total_tabs == 0 || list_rows == 0 {
        return TabWindow {
            scroll_offset: 0,
            visible_count: 0,
            hidden_above: 0,
            hidden_below: 0,
        };
    }

    if total_tabs <= list_rows {
        return TabWindow {
            scroll_offset: 0,
            visible_count: total_tabs,
            hidden_above: 0,
            hidden_below: 0,
        };
    }

    let scroll_offset = clamp_scroll_offset(total_tabs, list_rows, raw_offset);

    if list_rows == 1 {
        return TabWindow {
            scroll_offset,
            visible_count: 1,
            hidden_above: 0,
            hidden_below: 0,
        };
    }

    if list_rows == 2 {
        if scroll_offset == 0 {
            return TabWindow {
                scroll_offset: 0,
                visible_count: 1,
                hidden_above: 0,
                hidden_below: total_tabs - 1,
            };
        }
        return TabWindow {
            scroll_offset,
            visible_count: 1,
            hidden_above: scroll_offset,
            hidden_below: 0,
        };
    }

    let has_up = scroll_offset > 0;
    let remaining_after_up = list_rows - usize::from(has_up);
    let tabs_from_offset = total_tabs - scroll_offset;

    let (visible_count, has_down) = if tabs_from_offset <= remaining_after_up {
        (tabs_from_offset, false)
    } else {
        (remaining_after_up.saturating_sub(1).max(1), true)
    };

    let hidden_above = if has_up { scroll_offset } else { 0 };
    let hidden_below = if has_down {
        total_tabs.saturating_sub(scroll_offset + visible_count)
    } else {
        0
    };

    TabWindow {
        scroll_offset,
        visible_count,
        hidden_above,
        hidden_below,
    }
}

fn adjust_scroll_for_active(
    total_tabs: usize,
    list_rows: usize,
    current_offset: usize,
    active_idx: usize,
) -> usize {
    if total_tabs == 0 || list_rows == 0 || total_tabs <= list_rows {
        return 0;
    }

    let mut offset = clamp_scroll_offset(total_tabs, list_rows, current_offset);

    if active_idx < offset {
        offset = active_idx;
    }

    let max_off = max_scroll_offset(total_tabs, list_rows);
    loop {
        let win = compute_tab_window(total_tabs, list_rows, offset);
        if active_idx >= win.scroll_offset && active_idx < win.scroll_offset + win.visible_count {
            return win.scroll_offset;
        }
        if offset >= max_off {
            return max_off;
        }
        offset += 1;
    }
}

// ---------------------------------------------------------------------------
// Unicode-Safe Display Width & Truncation Helpers
// ---------------------------------------------------------------------------

fn sanitize_single_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn sanitize_rename_input(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

fn truncate_to_width(text: &str, max_width: usize, ellipsis: &str) -> String {
    if max_width == 0 {
        return String::new();
    }
    let clean = sanitize_single_line(text);
    if display_width(&clean) <= max_width {
        return clean;
    }

    let ellipsis_w = display_width(ellipsis);
    if max_width <= ellipsis_w {
        let mut out = String::new();
        let mut w = 0;
        for ch in ellipsis.chars() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if w + cw > max_width {
                break;
            }
            out.push(ch);
            w += cw;
        }
        return out;
    }

    let budget = max_width - ellipsis_w;
    let mut out = String::new();
    let mut w = 0;
    for ch in clean.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push_str(ellipsis);
    out
}

fn tail_to_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let clean = sanitize_single_line(text);
    if display_width(&clean) <= max_width {
        return clean;
    }
    let mut chars_rev = Vec::new();
    let mut w = 0;
    for ch in clean.chars().rev() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > max_width {
            break;
        }
        chars_rev.push(ch);
        w += cw;
    }
    chars_rev.into_iter().rev().collect()
}

fn pad_to_width(text: &str, target_width: usize) -> String {
    let w = display_width(text);
    if w >= target_width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(target_width - w))
    }
}

fn center_to_width(text: &str, target_width: usize) -> String {
    let w = display_width(text);
    if w >= target_width {
        return text.to_string();
    }
    let remaining = target_width - w;
    let left = remaining / 2;
    let right = remaining - left;
    format!("{}{text}{}", " ".repeat(left), " ".repeat(right))
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use zellij_utils::input::layout::{Layout, Run, RunPluginLocation, SplitDirection, SplitSize};

    fn make_tab(position: usize, tab_id: usize, name: &str, active: bool) -> TabInfo {
        TabInfo {
            position,
            tab_id,
            name: name.to_string(),
            active,
            display_area_columns: 320,
            ..Default::default()
        }
    }

    #[test]
    fn default_profiles_match_requirements() {
        let profiles = parse_profiles(&BTreeMap::new());
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0], Profile::new("PowerShell", "powershell.exe", vec![]));
        assert_eq!(profiles[1], Profile::new("WSL (Ubuntu)", "wsl.exe", vec![]));
        assert_eq!(profiles[2], Profile::new("CMD", "cmd.exe", vec![]));
    }

    #[test]
    fn custom_profiles_sort_numerically_and_support_args() {
        let mut cfg = BTreeMap::new();
        cfg.insert("profile_10".into(), "Git Bash|bash.exe|--login|-i".into());
        cfg.insert("profile_2".into(), "WSL Debian|wsl.exe|-d|Debian".into());
        cfg.insert("profile_1".into(), "PowerShell|powershell.exe".into());

        let profiles = parse_profiles(&cfg);
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0].name, "PowerShell");
        assert_eq!(profiles[1].name, "WSL Debian");
        assert_eq!(profiles[1].args, vec!["-d", "Debian"]);
        assert_eq!(profiles[2].name, "Git Bash");
        assert_eq!(profiles[2].args, vec!["--login", "-i"]);
    }

    #[test]
    fn semicolon_profiles_syntax_works() {
        let mut cfg = BTreeMap::new();
        cfg.insert(
            "profiles".into(),
            "PowerShell=powershell.exe; WSL=wsl.exe; CMD=cmd.exe".into(),
        );
        let profiles = parse_profiles(&cfg);
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[1].command, "wsl.exe");
    }

    #[test]
    fn normalize_windows_plugin_location_parses_cleanly_in_zellij() {
        let inputs = [
            r"file:C:\Users\alice\AppData\Roaming\Zellij\data\plugins\vertical-tabs.wasm",
            "file:/C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
            "file:///C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
            "file:C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
        ];
        for raw in inputs {
            let norm = normalize_plugin_location(raw);
            assert_eq!(
                norm,
                "file:C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"
            );
            let parsed = RunPluginLocation::parse(&norm, None).expect("must parse in Zellij");
            match parsed {
                RunPluginLocation::File(path) => {
                    assert!(!path.to_string_lossy().starts_with('/'));
                    assert!(path.to_string_lossy().starts_with("C:"));
                }
                other => panic!("expected File location, got {:?}", other),
            }
        }

        // Tilde-based portable default plugin location must also expand cleanly in Zellij
        for raw in [
            DEFAULT_PLUGIN_LOCATION,
            r"file:~\AppData\Roaming\Zellij\data\plugins\vertical-tabs.wasm",
            "file:/~/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
        ] {
            let norm = normalize_plugin_location(raw);
            assert_eq!(norm, DEFAULT_PLUGIN_LOCATION);
            let parsed = RunPluginLocation::parse(&norm, None).expect("tilde location must parse");
            match parsed {
                RunPluginLocation::File(path) => {
                    let s = path.to_string_lossy().replace('\\', "/");
                    assert!(
                        !s.starts_with('~'),
                        "shellexpand must expand leading tilde: {s}"
                    );
                    assert!(s.ends_with("/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"));
                }
                other => panic!("expected File location, got {:?}", other),
            }
        }
    }

    #[test]
    fn generated_new_tab_kdl_has_dual_slots_and_parses_in_zellij_046() {
        let mut cfg = BTreeMap::new();
        cfg.insert("sidebar_width".into(), "24".into());
        cfg.insert("profile_1".into(), "PowerShell|powershell.exe".into());
        cfg.insert("profile_2".into(), "WSL (Ubuntu)|wsl.exe|-d|Ubuntu".into());
        cfg.insert("caller_cwd".into(), "C:/work".into()); // reserved: must be stripped

        let profile = Profile::new("WSL (Ubuntu)", "wsl.exe", vec!["-d".into(), "Ubuntu".into()]);
        let kdl = build_new_tab_layout(&profile, DEFAULT_PLUGIN_LOCATION, 8, &cfg);
        assert!(!kdl.contains("caller_cwd"));

        let layout = Layout::from_kdl(&kdl, None, None, None).expect("KDL must parse cleanly");
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.focused_tab_index, Some(0));

        let (tab_name, tiled, _) = &layout.tabs[0];
        assert_eq!(tab_name.as_deref(), Some("WSL (Ubuntu)"));
        let split = &tiled.children[0];
        assert_eq!(split.children_split_direction, SplitDirection::Vertical);
        assert_eq!(split.children.len(), 5);

        let slim = &split.children[0];
        assert_eq!(slim.split_size, Some(SplitSize::Fixed(SLIM_SIDEBAR_WIDTH)));
        assert_eq!(slim.borderless, Some(true));
        assert!(matches!(slim.run, Some(Run::Plugin(_))));

        let narrow = &split.children[1];
        assert_eq!(
            narrow.split_size,
            Some(SplitSize::Fixed(NARROW_SIDEBAR_WIDTH))
        );
        assert_eq!(narrow.borderless, Some(true));
        assert!(matches!(narrow.run, Some(Run::Plugin(_))));

        let medium = &split.children[2];
        assert_eq!(
            medium.split_size,
            Some(SplitSize::Fixed(MEDIUM_SIDEBAR_WIDTH))
        );
        assert_eq!(medium.borderless, Some(true));
        assert!(matches!(medium.run, Some(Run::Plugin(_))));

        let main = &split.children[3];
        assert_eq!(main.split_size, Some(SplitSize::Percent(8)));
        assert_eq!(main.borderless, Some(true));
        assert!(matches!(main.run, Some(Run::Plugin(_))));

        let main_pane = &split.children[4];
        assert_eq!(main_pane.focus, Some(true));
        match &main_pane.run {
            Some(Run::Command(cmd)) => {
                assert_eq!(cmd.command.to_string_lossy(), "wsl.exe");
                assert_eq!(cmd.args, vec!["-d", "Ubuntu"]);
                assert!(!cmd.hold_on_close);
            }
            other => panic!("expected Command pane, got {:?}", other),
        }
    }

    #[test]
    fn should_take_step_toward_and_shrink_floor_behave_accurately() {
        assert_eq!(should_take_step_toward(25, 24, 16), None);
        assert!(!can_shrink_natively(25, 320));
        assert!(can_shrink_natively(41, 320));
        assert_eq!(should_take_step_toward(12, 24, 8), Some(Resize::Increase));
        assert_eq!(should_take_step_toward(20, 24, 8), None);
    }

    #[test]
    fn mouse_hold_and_release_are_ignored_without_triggering_redraw() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.slots.insert(10, SlotState::new(SlotRole::Main));
        if let Some(s) = plugin.slots.get_mut(&10) {
            s.rows = 12;
            s.cols = 24;
        }
        plugin.tabs = vec![make_tab(0, 10, "PowerShell", true)];

        assert_eq!(
            plugin.handle_mouse(10, Mouse::Hold(4, 23)),
            RenderResponse::Nothing
        );
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Release(4, 15)),
            RenderResponse::Nothing
        );
    }

    #[test]
    fn japanese_truncation_never_breaks_utf8_or_exceeds_width() {
        let text = "開発環境 PowerShell 日本語テスト長いタブ名";
        for max_w in 0..=40 {
            let truncated = truncate_to_width(text, max_w, "…");
            assert!(display_width(&truncated) <= max_w);
        }
        assert_eq!(truncate_to_width("あいうえお", 5, "…"), "あい…");
        assert_eq!(truncate_to_width("あいうえお", 6, "…"), "あい…");
        assert_eq!(truncate_to_width("あいうえお", 10, "…"), "あいうえお");
        assert_eq!(truncate_to_width("PowerShell", 6, "…"), "Power…");
    }

    #[test]
    fn overflow_and_active_auto_scroll_keep_active_in_view() {
        let total = 10;
        let list_rows = 5;
        for active_idx in 0..total {
            let off = adjust_scroll_for_active(total, list_rows, 0, active_idx);
            let win = compute_tab_window(total, list_rows, off);
            assert!(
                active_idx >= win.scroll_offset
                    && active_idx < win.scroll_offset + win.visible_count
            );
            assert_eq!(
                win.hidden_above + win.visible_count + win.hidden_below,
                total
            );
        }
    }

    #[test]
    fn render_plan_places_control_bar_above_action_bar_and_supports_slim_rail() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.tabs = vec![
            make_tab(0, 10, "PowerShell", true),
            make_tab(1, 11, "WSL (Ubuntu)", false),
            make_tab(2, 12, "CMD", false),
        ];

        // Main 24-col sidebar:
        // Row 0 = ControlBar, Row 1 = Separator, Row 2 = ActionBar, Row 3 = Separator, Row 4 = Tab 0
        let plan = plugin.compute_layout(10, 24, false);
        assert!(matches!(plan.rows[0], RowKind::ControlBar(_)));
        if let RowKind::ControlBar(c) = plan.rows[0] {
            assert_eq!((c.toggle_start, c.toggle_end), (1, 5)); // [|<]
            assert_eq!((c.shrink_start, c.shrink_end), (15, 18)); // [-]
            assert_eq!((c.grow_start, c.grow_end), (19, 22)); // [+]
        }
        assert_eq!(plan.rows[1], RowKind::Separator);
        assert_eq!(
            plan.rows[2],
            RowKind::ActionBar {
                dropdown_start_col: 17,
                dropdown_end_col: 22,
            }
        );
        assert_eq!(plan.rows[3], RowKind::Separator);
        assert_eq!(
            plan.rows[4],
            RowKind::TabItem {
                tab_idx: 0,
                close_start_col: 19,
                close_end_col: 22,
            }
        );

        // Slim 7-col rail:
        // Row 0 = centered [>|], Row 1 = Separator, Row 2 = [+][v], Row 3 = Separator, Row 4 = Tab 0
        let slim = plugin.compute_layout(10, SLIM_SIDEBAR_WIDTH, true);
        if let RowKind::ControlBar(c) = slim.rows[0] {
            assert_eq!((c.toggle_start, c.toggle_end), (1, 5)); // [>|]
            assert_eq!(c.shrink_end, 0);
            assert_eq!(c.grow_end, 0);
        } else {
            panic!("Row 0 must be ControlBar");
        }
        assert_eq!(slim.rows[1], RowKind::Separator);
        assert!(matches!(slim.rows[2], RowKind::ActionBar { .. }));
        assert_eq!(slim.rows[3], RowKind::Separator);
        assert_eq!(
            slim.rows[4],
            RowKind::TabItem {
                tab_idx: 0,
                close_start_col: 0,
                close_end_col: 0,
            }
        );

        // Render must not panic at any narrow or wide dimensions
        for (role, cols) in [
            (SlotRole::Slim, 4),
            (SlotRole::Slim, SLIM_SIDEBAR_WIDTH),
            (SlotRole::Main, 12),
            (SlotRole::Main, 24),
            (SlotRole::Main, 48),
        ] {
            for rows in [1, 2, 5, 12] {
                let frame = plugin.render_frame_for_slot(rows, cols, role, None);
                assert!(!frame.is_empty());
            }
        }
    }

    #[test]
    fn vertical_tabs_layout_file_parses_cleanly() {
        let kdl = include_str!("../vertical-tabs.kdl");
        let layout = Layout::from_kdl(kdl, None, None, None).expect("vertical-tabs.kdl must parse");
        assert!(layout.template.is_some(), "default_tab_template must exist");
        assert_eq!(layout.tabs.len(), 1);
    }

    #[test]
    fn unicode_key_events_survive_protobuf_roundtrip_without_u8_truncation() {
        for ch in ['a', 'Z', 'あ', 'い', 'う', '漢', '字', 'ン', 'ー', '！', '🚀'] {
            let original = Event::Key(KeyWithModifier::new(BareKey::Char(ch)));
            let pb: ProtobufEvent = original.clone().try_into().expect("encode Key event");
            let encoded = pb.encode_to_vec();
            let decoded =
                decode_event_preserving_unicode(&encoded).expect("decode Key preserving Unicode");
            assert_eq!(decoded, original, "failed roundtrip for {ch:?}");
        }

        // Named keys and modifiers must also roundtrip identically
        let named_cases = [
            KeyWithModifier::new(BareKey::Enter),
            KeyWithModifier::new(BareKey::Esc),
            KeyWithModifier::new(BareKey::Backspace),
            KeyWithModifier::new(BareKey::Char('c')).with_ctrl_modifier(),
            KeyWithModifier::new(BareKey::Char('a')).with_shift_modifier(),
        ];
        for key in named_cases {
            let original = Event::Key(key);
            let pb: ProtobufEvent = original.clone().try_into().expect("encode Key event");
            let decoded = decode_event_preserving_unicode(&pb.encode_to_vec()).unwrap();
            assert_eq!(decoded, original);
        }
    }

    #[test]
    fn rename_accepts_japanese_keys_pasted_text_backspace_and_tracks_cursor() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.slots.insert(10, SlotState::new(SlotRole::Main));
        plugin.slots.insert(20, SlotState::new(SlotRole::Main));
        plugin.tabs = vec![make_tab(0, 100, "PowerShell", true)];

        // Start renaming tab 0 on slot 10 and clear existing buffer with Ctrl+U
        assert!(plugin.start_rename(10, 0));
        assert_eq!(
            plugin.handle_key(KeyWithModifier::new(BareKey::Char('u')).with_ctrl_modifier()),
            RenderResponse::All
        );

        // Input Japanese characters via Key events
        for ch in ['開', '発'] {
            assert_eq!(
                plugin.handle_key(KeyWithModifier::new(BareKey::Char(ch))),
                RenderResponse::All
            );
        }

        // Input Japanese string via PastedText (IME commit / clipboard paste with CRLF)
        assert_eq!(
            plugin.handle_pasted_text("環境\r\nテスト\n".to_string()),
            RenderResponse::All
        );
        assert_eq!(plugin.renaming.as_ref().unwrap().buffer, "開発環境テスト");

        // Remove 3 full-width chars via Backspace
        for _ in 0..3 {
            assert_eq!(
                plugin.handle_key(KeyWithModifier::new(BareKey::Backspace)),
                RenderResponse::All
            );
        }
        assert_eq!(plugin.renaming.as_ref().unwrap().buffer, "開発環境");

        // Cursor position on rename slot 10: Row 4 (Tab 0), Col = "> "(2) + "開発環境"(8) = 10
        let (_frame, cursor_slot10) =
            plugin.render_frame_and_cursor_for_slot(Some(10), 12, 24, SlotRole::Main, None);
        assert_eq!(cursor_slot10, Some((10, 4)));

        // Other slot 20 must not claim cursor
        let (_frame2, cursor_slot20) =
            plugin.render_frame_and_cursor_for_slot(Some(20), 12, 24, SlotRole::Main, None);
        assert_eq!(cursor_slot20, None);

        // PastedText outside rename mode is ignored
        plugin.finish_rename(false);
        assert!(plugin.renaming.is_none());
        assert_eq!(
            plugin.handle_pasted_text("無視される".to_string()),
            RenderResponse::Nothing
        );
    }

    #[test]
    fn shared_width_syncs_across_tabs_and_persists_across_new_tab_config() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.tabs = vec![
            make_tab(0, 1, "Tab1", true),
            make_tab(1, 2, "Tab2", false),
        ];

        let mut slim1 = SlotState::new(SlotRole::Slim);
        slim1.cols = SLIM_SIDEBAR_WIDTH;
        let mut main1 = SlotState::new(SlotRole::Main);
        main1.cols = 25;
        let mut main2 = SlotState::new(SlotRole::Main);
        main2.cols = 25;
        plugin.slots.insert(1, slim1);
        plugin.slots.insert(10, main1);
        plugin.slots.insert(20, main2);

        // Grow from Tab1's main slot (10) -> Tab2's main slot (20) syncs immediately (320 * 13% = 42)
        plugin.grow_all_main_slots(10);
        assert_eq!(plugin.width_sync_epoch, 1);
        assert_eq!(plugin.shared_main_cols, Some(42));
        assert_eq!(plugin.sidebar_width, 42);
        assert_eq!(plugin.slots[&10].synced_width_epoch, 1);
        assert_eq!(plugin.slots[&20].synced_width_epoch, 1);
        assert_eq!(plugin.slots[&20].cols, 42);

        // New tab template config with sidebar_width="24" must NOT overwrite user's shared width
        let mut new_tab_cfg = BTreeMap::new();
        new_tab_cfg.insert("sidebar_width".into(), "24".into());
        new_tab_cfg.insert("profile_1".into(), "PowerShell|powershell.exe".into());
        plugin.apply_configuration(new_tab_cfg);
        assert_eq!(plugin.sidebar_width, 42);
        assert_eq!(plugin.desired_main_cols_for_screen(), Some(42));

        // Window resize changes screen_cols (320 -> 200): desired cols scales proportionally
        plugin.tabs[0].display_area_columns = 200;
        let scaled = plugin.desired_main_cols_for_screen().unwrap();
        assert!((24..=28).contains(&scaled), "unexpected scaled width: {scaled}");

        // Restore 320 cols: step 1 (13%) -> shrink to step 0 (8% = 26 cols), then next shrink collapses
        plugin.tabs[0].display_area_columns = 320;
        assert!(!plugin.shrink_all_main_slots(10));
        assert!(!plugin.collapsed);
        assert_eq!(plugin.shared_resize_steps, Some(0));
        assert!(plugin.shrink_all_main_slots(10));
        assert!(plugin.collapsed);
    }

    #[test]
    fn normalize_cwd_path_strips_windows_unc_prefix() {
        assert_eq!(normalize_cwd_path(r"\\?\C:\work\app\"), "C:/work/app");
        assert_eq!(normalize_cwd_path(r"\\?\C:\"), "C:/");
        assert_eq!(
            normalize_cwd_path(r"\\?\UNC\server\share\dir\"),
            "//server/share/dir"
        );
        assert_eq!(normalize_cwd_path(r"C:\Users\alice"), "C:/Users/alice");
        assert_eq!(normalize_cwd_path("  "), "");
    }

    #[test]
    fn persisted_state_kdl_roundtrips_and_parses_in_zellij_046() {
        let original = PersistedState {
            width_cols: Some(41),
            width_percent: Some(13),
            width_tier: Some(SidebarTier::Medium),
            collapsed: Some(false),
            tabs: vec![
                SavedTab {
                    name: "開発 \"API\" 環境".to_string(),
                    command: "powershell.exe".to_string(),
                    args: vec!["-NoLogo".to_string()],
                    cwd: Some("C:/work/zellij-vertical-tabs".to_string()),
                },
                SavedTab {
                    name: "WSL (Ubuntu)".to_string(),
                    command: "wsl.exe".to_string(),
                    args: vec!["-d".to_string(), "Ubuntu".to_string()],
                    cwd: Some("C:/Users/alice".to_string()),
                },
                SavedTab {
                    name: "CMD".to_string(),
                    command: "cmd.exe".to_string(),
                    args: vec![],
                    cwd: None,
                },
            ],
        };

        let kdl = serialize_persisted_state_kdl(&original);

        // Must be accepted by Zellij 0.46.1's actual KDL layout validator (used by save_layout)
        let layout = Layout::from_kdl(&kdl, None, None, None)
            .expect("serialized persisted state must be valid Zellij KDL");
        assert_eq!(layout.tabs.len(), 3);
        assert_eq!(layout.tabs[0].0.as_deref(), Some("開発 \"API\" 環境"));
        match &layout.tabs[0].1.children[0].run {
            Some(Run::Command(cmd)) => {
                assert_eq!(cmd.command.to_string_lossy(), "powershell.exe");
                assert_eq!(cmd.args, vec!["-NoLogo"]);
                assert_eq!(
                    cmd.cwd.as_ref().map(|p| p.to_string_lossy().replace('\\', "/")),
                    Some("C:/work/zellij-vertical-tabs".to_string())
                );
            }
            other => panic!("expected Command pane, got {:?}", other),
        }

        // Custom lightweight parser must roundtrip every field identically
        let parsed = parse_persisted_state_kdl(&kdl);
        assert_eq!(parsed, original);
    }

    #[test]
    fn generated_tab_kdl_with_cwd_parses_cwd_in_zellij_046() {
        let mut cfg = BTreeMap::new();
        cfg.insert("sidebar_width".into(), "24".into());
        cfg.insert("state_layout".into(), "_zvt_test_state".into());

        let kdl = build_tab_layout_with_cwd(
            "バックエンド開発",
            "powershell.exe",
            &[],
            Some(r"\\?\C:\work\my-app\"),
            DEFAULT_PLUGIN_LOCATION,
            10,
            &cfg,
        );
        let layout =
            Layout::from_kdl(&kdl, None, None, None).expect("generated tab KDL with cwd must parse");
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].0.as_deref(), Some("バックエンド開発"));
        let split = &layout.tabs[0].1.children[0];
        let main_pane = &split.children[4];
        match &main_pane.run {
            Some(Run::Command(cmd)) => {
                assert_eq!(cmd.command.to_string_lossy(), "powershell.exe");
                assert_eq!(
                    cmd.cwd.as_ref().map(|p| p.to_string_lossy().replace('\\', "/")),
                    Some("C:/work/my-app".to_string())
                );
            }
            other => panic!("expected Command pane, got {:?}", other),
        }
    }

    #[test]
    fn dormant_tabs_load_deduplicate_render_wake_and_dismiss() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.slots.insert(10, SlotState::new(SlotRole::Main));
        if let Some(s) = plugin.slots.get_mut(&10) {
            s.rows = 12;
            s.cols = 24;
        }
        plugin.tabs = vec![make_tab(0, 1, "PowerShell", true)];
        plugin.live_tab_meta.insert(
            1,
            LiveTabMeta {
                command: "powershell.exe".to_string(),
                args: vec![],
                cwd: Some("C:/Users/alice".to_string()),
            },
        );

        // Saved state has:
        // 1) Same PowerShell in C:/Users/alice -> deduplicated against startup live tab
        // 2) PowerShell in a DIFFERENT cwd C:/work/app -> preserved as dormant tab
        // 3) WSL tab -> preserved as dormant tab
        let saved = PersistedState {
            width_cols: Some(41),
            width_percent: Some(13),
            width_tier: None,
            collapsed: Some(false),
            tabs: vec![
                SavedTab {
                    name: "PowerShell".to_string(),
                    command: "powershell.exe".to_string(),
                    args: vec![],
                    cwd: Some("C:/Users/alice".to_string()),
                },
                SavedTab {
                    name: "開発環境".to_string(),
                    command: "powershell.exe".to_string(),
                    args: vec![],
                    cwd: Some("C:/work/app".to_string()),
                },
                SavedTab {
                    name: "WSL (Ubuntu)".to_string(),
                    command: "wsl.exe".to_string(),
                    args: vec![],
                    cwd: Some("C:/Users/alice".to_string()),
                },
            ],
        };
        let raw_kdl = serialize_persisted_state_kdl(&saved);
        plugin.apply_loaded_persisted_state(saved, raw_kdl);

        assert!(plugin.state_loaded);
        assert_eq!(plugin.shared_main_cols, Some(41));
        assert_eq!(plugin.dormant_tabs.len(), 2);
        assert_eq!(plugin.dormant_tabs[0].name, "開発環境");
        assert_eq!(plugin.dormant_tabs[1].name, "WSL (Ubuntu)");

        // Layout: Row 0=Ctrl, 1=Sep, 2=Action, 3=Sep, 4=LiveTab(0), 5=DormantHeader(2), 6=Dormant(0), 7=Dormant(1)
        let plan = plugin.compute_layout(12, 24, false);
        assert!(matches!(plan.rows[4], RowKind::TabItem { tab_idx: 0, .. }));
        assert_eq!(plan.rows[5], RowKind::DormantHeader { count: 2 });
        let (close_start, close_end) = match plan.rows[7] {
            RowKind::DormantTabItem {
                dormant_idx: 1,
                close_start_col,
                close_end_col,
            } => (close_start_col, close_end_col),
            ref other => panic!("expected DormantTabItem(1), got {:?}", other),
        };
        assert!(close_end > close_start);

        // Rendering both main and slim modes must include labels without panicking
        let main_frame = plugin.render_frame_for_slot(12, 24, SlotRole::Main, Some((6, 4)));
        assert!(main_frame.contains("Saved (2)"));
        assert!(main_frame.contains("開発環境"));
        let slim_frame =
            plugin.render_frame_for_slot(12, SLIM_SIDEBAR_WIDTH, SlotRole::Slim, None);
        assert!(slim_frame.contains("z1"));

        // Click [x] on dormant tab 1 (Row 7) -> dismissed without launching
        assert_eq!(
            plugin.handle_mouse(10, Mouse::LeftClick(7, close_start)),
            RenderResponse::All
        );
        assert_eq!(plugin.dormant_tabs.len(), 1);
        assert_eq!(plugin.dormant_tabs[0].name, "開発環境");
        assert!(plugin.pending_launches.is_empty());

        // Click body of dormant tab 0 (Row 6) -> woke into pending launch, preserved in persisted state
        assert_eq!(
            plugin.handle_mouse(10, Mouse::LeftClick(6, 4)),
            RenderResponse::All
        );
        assert!(plugin.dormant_tabs.is_empty());
        assert_eq!(plugin.pending_launches.len(), 1);
        assert_eq!(plugin.pending_launches[0].name, "開発環境");
        assert_eq!(
            plugin.pending_launches[0].meta.cwd.as_deref(),
            Some("C:/work/app")
        );

        let next_state = plugin.build_persisted_state();
        assert_eq!(next_state.tabs.len(), 2);
        assert_eq!(next_state.tabs[0].name, "PowerShell");
        assert_eq!(next_state.tabs[1].name, "開発環境");
        assert_eq!(next_state.tabs[1].cwd.as_deref(), Some("C:/work/app"));
    }

    #[test]
    fn pane_update_before_tab_update_is_cached_and_applied_once_tabs_arrive() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;

        // PaneUpdate arrives BEFORE TabUpdate (self.tabs is still empty)
        let mut panes_map = std::collections::HashMap::new();
        panes_map.insert(
            0usize,
            vec![PaneInfo {
                id: 7,
                is_plugin: false,
                is_focused: true,
                terminal_command: Some("cmd.exe".to_string()),
                ..Default::default()
            }],
        );
        assert!(!plugin.handle_pane_update(PaneManifest { panes: panes_map }));
        assert!(!plugin.pane_manifest_seen);

        // Once tabs arrive, cached manifest is applied cleanly
        plugin.tabs = vec![make_tab(0, 10, "作業", true)];
        assert!(plugin.apply_cached_pane_manifest());
        assert!(plugin.pane_manifest_seen);
        assert_eq!(plugin.tab_primary_pane.get(&10), Some(&7));
        assert_eq!(plugin.live_tab_meta[&10].command, "cmd.exe");
    }

    #[test]
    fn narrow_main_control_bar_always_preserves_grow_button_and_shrink_collapses_cleanly() {
        // Even at ultra-narrow Main widths, [+] must NEVER disappear (no dead-end state)
        for inner_cols in 3..=24 {
            let ctrl = control_bar_layout(inner_cols, false);
            assert!(
                ctrl.grow_end > ctrl.grow_start,
                "grow button disappeared at inner_cols={inner_cols}: {ctrl:?}"
            );
        }

        // At 175-col screen (user's desktop width), 13% = 23 cols (step 1).
        // Clicking [-] would drop to 8% = 14 cols (< MIN_EXPANDED_COLS=17), so it must
        // collapse straight into the 7-col slim rail and preserve step 1 for [>|] restore.
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.tabs = vec![TabInfo {
            position: 0,
            tab_id: 1,
            name: "PowerShell".to_string(),
            active: true,
            display_area_columns: 175,
            ..Default::default()
        }];
        plugin.slots.insert(1, SlotState::new(SlotRole::Slim));
        let mut main1 = SlotState::new_with_base(SlotRole::Main, 8);
        main1.cols = 23;
        main1.current_steps = 1;
        plugin.slots.insert(10, main1);
        plugin.shared_resize_steps = Some(1);
        plugin.shared_main_percent = Some(13);

        assert!(plugin.shrink_all_main_slots(10));
        assert!(plugin.collapsed);
        assert_eq!(plugin.shared_resize_steps, Some(1));
        assert_eq!(plugin.effective_sidebar_percent(), 13);

        // Expanding from slim rail restores step 1 (13%) cleanly
        plugin.set_collapsed(false);
        assert!(!plugin.collapsed);
        assert_eq!(plugin.slots[&10].current_steps, 1);
    }

    #[test]
    fn resize_grid_keeps_existing_and_new_tabs_on_exact_same_percent_and_dormant_shows_folder() {
        assert_eq!(steps_to_percent(0), 8);
        assert_eq!(steps_to_percent(1), 13);
        assert_eq!(steps_to_percent(2), 18);
        assert_eq!(snap_percent_to_steps(12), 1);
        assert_eq!(snap_percent_to_steps(13), 1);
        assert_eq!(snap_percent_to_steps(18), 2);

        // Dormant tab with default profile name appends folder leaf for instant recognition
        let profiles = default_profiles();
        let default_named = SavedTab {
            name: "PowerShell".to_string(),
            command: "powershell.exe".to_string(),
            args: vec![],
            cwd: Some("C:/work/my-app".to_string()),
        };
        assert_eq!(
            dormant_display_label(&default_named, &profiles),
            "PowerShell (my-app)"
        );

        let custom_named = SavedTab {
            name: "開発環境".to_string(),
            command: "powershell.exe".to_string(),
            args: vec![],
            cwd: Some("C:/work/my-app".to_string()),
        };
        assert_eq!(dormant_display_label(&custom_named, &profiles), "開発環境");
    }

    #[test]
    fn powershell_cwd_hook_injects_on_launch_and_strips_on_persist() {
        // Default PowerShell launch gets the non-invasive CWD sync wrapper
        let ps_args = effective_launch_args("powershell.exe", &[]);
        assert_eq!(ps_args.len(), 3);
        assert_eq!(ps_args[0], "-NoExit");
        assert_eq!(ps_args[1], "-Command");
        assert!(ps_args[2].contains(POWERSHELL_CWD_SYNC_MARKER));

        // Custom PowerShell args and non-PowerShell shells stay untouched
        let custom_ps = effective_launch_args("pwsh.exe", &["-NoLogo".to_string()]);
        assert_eq!(custom_ps, vec!["-NoLogo"]);
        let cmd_args = effective_launch_args("cmd.exe", &[]);
        assert!(cmd_args.is_empty());

        // Persisting strips the internal hook so vertical-tabs-state.kdl stays clean
        assert!(strip_internal_cwd_hook_args(&ps_args).is_empty());
        let state = PersistedState {
            width_cols: Some(23),
            width_percent: Some(13),
            width_tier: None,
            collapsed: Some(false),
            tabs: vec![SavedTab {
                name: "PowerShell".to_string(),
                command: "powershell.exe".to_string(),
                args: ps_args,
                cwd: Some("C:/Windows/Temp".to_string()),
            }],
        };
        let kdl = serialize_persisted_state_kdl(&state);
        assert!(!kdl.contains(POWERSHELL_CWD_SYNC_MARKER));
        let parsed = parse_persisted_state_kdl(&kdl);
        assert!(parsed.tabs[0].args.is_empty());
        assert_eq!(parsed.tabs[0].cwd.as_deref(), Some("C:/Windows/Temp"));
    }

    #[test]
    fn window_resize_drift_self_heals_without_double_sending_and_skips_stale_inactive_tabs() {
        assert_eq!(nearest_steps_for_cols(20, 250), 0);
        assert_eq!(nearest_steps_for_cols(33, 250), 1);
        assert_eq!(nearest_steps_for_cols(45, 250), 2);
        assert_eq!(nearest_steps_for_cols(58, 250), 3);
        assert_eq!(nearest_steps_for_cols(25, 110), 3);
        assert_eq!(nearest_steps_for_cols(4, 50), 0);
        assert_eq!(nearest_steps_for_cols(7, 50), 1);
        assert_eq!(nearest_steps_for_cols(9, 50), 2);

        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.state_loaded = true;
        plugin.last_known_screen_cols = Some(110);
        plugin.shared_resize_steps = Some(3);
        plugin.shared_main_percent = Some(23);

        // Two tabs both fitted at 110 cols (23% = 25 cols)
        let mut s1 = SlotState::new_with_base(SlotRole::Main, 8);
        s1.cols = 25;
        s1.current_steps = 3;
        s1.initial_width_fitted = true;
        let mut s2 = SlotState::new_with_base(SlotRole::Main, 8);
        s2.cols = 25;
        s2.current_steps = 3;
        s2.initial_width_fitted = true;
        plugin.slots.insert(10, s1);
        plugin.slots.insert(20, s2);
        plugin.slots.insert(1, SlotState::new(SlotRole::Slim));
        plugin.slot_to_tab_id.insert(10, 100);
        plugin.slot_to_tab_id.insert(20, 200);
        plugin.tab_display_cols.insert(100, 110);
        plugin.tab_display_cols.insert(200, 250);

        // Window resized from 110 -> 250 while Tab 2 (id=200) is active; Tab 1 (id=100) still in 110-col space
        let t1 = TabInfo {
            position: 0,
            tab_id: 100,
            name: "T1".to_string(),
            active: false,
            display_area_columns: 250,
            ..Default::default()
        };
        let t2 = TabInfo {
            position: 1,
            tab_id: 200,
            name: "T2".to_string(),
            active: true,
            display_area_columns: 250,
            ..Default::default()
        };
        plugin.update(Event::TabUpdate(vec![t1.clone(), t2.clone()]), Default::default());
        assert_eq!(plugin.last_known_screen_cols, Some(250));
        assert!(!plugin.is_slot_at_current_screen(10));
        assert!(plugin.is_slot_at_current_screen(20));

        // Zellij reset active T2 to 8% = 20 cols on resize -> dispatches full +3 batch in one jump
        plugin.test_resize_log.clear();
        plugin.maybe_sync_slot_to_shared_width(20, 20);
        assert_eq!(
            plugin.test_resize_log,
            vec![
                (20, Resize::Increase),
                (20, Resize::Increase),
                (20, Resize::Increase),
            ]
        );

        // Duplicate render at old width (20) AND intermediate renders (33, 45) while Zellij drains
        // the batch must NOT re-send anything (zero overshoot!)
        plugin.test_resize_log.clear();
        plugin.maybe_sync_slot_to_shared_width(20, 20);
        plugin.maybe_sync_slot_to_shared_width(20, 20);
        plugin.slots.get_mut(&20).unwrap().cols = 33;
        plugin.maybe_sync_slot_to_shared_width(20, 33);
        plugin.slots.get_mut(&20).unwrap().cols = 45;
        plugin.maybe_sync_slot_to_shared_width(20, 45);
        assert!(plugin.test_resize_log.is_empty());

        // Once Zellij delivers 58 cols (23%), pending sync clears cleanly with no further resizes
        plugin.slots.get_mut(&20).unwrap().cols = 58;
        plugin.maybe_sync_slot_to_shared_width(20, 58);
        assert!(plugin.test_resize_log.is_empty());
        assert!(plugin.slots[&20].pending_sync.is_none());
        assert_eq!(plugin.slots[&20].current_steps, 3);

        // Shrinking from T2 moves T2 (250-col space) down to step 2 (18%), while skipping stale T1 (110-col space)
        plugin.test_resize_log.clear();
        assert!(!plugin.shrink_all_main_slots(20));
        assert_eq!(plugin.shared_resize_steps, Some(2));
        assert_eq!(plugin.test_resize_log, vec![(20, Resize::Decrease)]);
        assert_eq!(plugin.slots[&10].synced_width_epoch, 0);

        // Switching to T1 triggers Zellij's deferred resize to 250 cols (resetting T1 to 8% = 20 cols).
        // T1 dispatches the full +2 batch in one jump and absorbs intermediate 33 cols without overshoot!
        let mut t1_active = t1;
        t1_active.active = true;
        let mut t2_inactive = t2;
        t2_inactive.active = false;
        plugin.update(Event::TabUpdate(vec![t1_active, t2_inactive]), Default::default());
        plugin.tab_display_cols.insert(100, 250);
        plugin.test_resize_log.clear();
        plugin.maybe_sync_slot_to_shared_width(10, 20);
        assert_eq!(
            plugin.test_resize_log,
            vec![(10, Resize::Increase), (10, Resize::Increase)]
        );
        plugin.test_resize_log.clear();
        plugin.slots.get_mut(&10).unwrap().cols = 33;
        plugin.maybe_sync_slot_to_shared_width(10, 33);
        assert!(plugin.test_resize_log.is_empty());
        plugin.slots.get_mut(&10).unwrap().cols = 45;
        plugin.maybe_sync_slot_to_shared_width(10, 45);
        assert!(plugin.test_resize_log.is_empty());
        assert!(plugin.slots[&10].pending_sync.is_none());
        assert_eq!(plugin.slots[&10].current_steps, 2);
    }

    #[test]
    fn settled_sync_stops_infinite_retry_when_host_clamps_pane_width() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.state_loaded = true;
        plugin.shared_resize_steps = Some(3);
        plugin.shared_main_percent = Some(23);
        plugin.tabs = vec![TabInfo {
            position: 0,
            tab_id: 1,
            name: "T1".to_string(),
            active: true,
            display_area_columns: 200,
            ..Default::default()
        }];
        let mut s1 = SlotState::new_with_base(SlotRole::Main, 8);
        s1.cols = 36; // 18% (step 2), host clamped and cannot grow to 23%
        s1.current_steps = 2;
        s1.initial_width_fitted = true;
        plugin.slots.insert(10, s1);

        // First attempt sends 1 Increase
        plugin.maybe_sync_slot_to_shared_width(10, 36);
        assert_eq!(plugin.test_resize_log.len(), 1);

        // Host keeps returning 36 cols -> waits pending_stale_limit then settles
        for _ in 0..20 {
            plugin.maybe_sync_slot_to_shared_width(10, 36);
        }
        assert_eq!(plugin.test_resize_log.len(), 1);
        assert_eq!(plugin.slots[&10].settled_sync, Some((200, 3)));
    }

    #[test]
    fn collapse_then_immediate_double_click_expands_in_single_batch_without_lag() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.state_loaded = true;
        plugin.shared_resize_steps = Some(3);
        plugin.shared_main_percent = Some(23);
        plugin.tabs = vec![TabInfo {
            position: 0,
            tab_id: 1,
            name: "T1".to_string(),
            active: true,
            display_area_columns: 250,
            ..Default::default()
        }];
        let mut slim = SlotState::new(SlotRole::Slim);
        slim.rows = 30;
        slim.cols = SLIM_SIDEBAR_WIDTH;
        let mut main = SlotState::new_with_base(SlotRole::Main, 8);
        main.rows = 30;
        main.cols = 58;
        main.current_steps = 3;
        main.initial_width_fitted = true;
        plugin.slots.insert(2, slim);
        plugin.slots.insert(4, main);
        plugin.slot_to_tab_id.insert(4, 1);
        plugin.tab_display_cols.insert(1, 250);

        // 1. Click [|<] on Main slot (row 0, col 2) -> collapses immediately
        assert_eq!(
            plugin.handle_mouse(4, Mouse::LeftClick(0, 2)),
            RenderResponse::All
        );
        assert!(plugin.collapsed);

        // 1b. A stale queued click delivered to the outgoing Main slot while collapsed is ignored
        assert_eq!(
            plugin.handle_mouse(4, Mouse::LeftClick(0, 2)),
            RenderResponse::Nothing
        );
        assert!(plugin.collapsed);

        // 2. Immediately click [>|] at the exact same coordinates: Zellij delivers Mouse::DoubleClick!
        // Must expand immediately (zero double-click lag) and send all 3 Increase steps in one batch.
        plugin.test_resize_log.clear();
        assert_eq!(
            plugin.handle_mouse(2, Mouse::DoubleClick(0, 2)),
            RenderResponse::All
        );
        assert!(!plugin.collapsed);
        assert_eq!(
            plugin.test_resize_log,
            vec![
                (4, Resize::Increase),
                (4, Resize::Increase),
                (4, Resize::Increase),
            ]
        );

        // 3. Intermediate renders during batch drain (20 -> 33 -> 45 -> 58) must NOT overshoot!
        plugin.test_resize_log.clear();
        for c in [20usize, 33, 45, 58] {
            plugin.slots.get_mut(&4).unwrap().cols = c;
            plugin.maybe_sync_slot_to_shared_width(4, c);
        }
        assert!(plugin.test_resize_log.is_empty());
        assert!(plugin.slots[&4].pending_sync.is_none());
        assert_eq!(plugin.slots[&4].current_steps, 3);

        // 4. Rapidly tapping [+] via DoubleClick also grows immediately without skipping clicks
        let ctrl = control_bar_layout(content_width(58), false);
        plugin.test_resize_log.clear();
        assert_eq!(
            plugin.handle_mouse(4, Mouse::DoubleClick(0, ctrl.grow_start)),
            RenderResponse::All
        );
        assert_eq!(plugin.shared_resize_steps, Some(4));
        assert_eq!(plugin.test_resize_log, vec![(4, Resize::Increase)]);
    }

    #[test]
    fn new_profile_tab_uses_default_home_cwd_and_wsl_cd_tilde() {
        // Default mode (Home): PowerShell & CMD use cwd="~", WSL also gets --cd ~
        let (ps_args, ps_cwd) =
            resolve_new_profile_launch("powershell.exe", &[], &NewTabCwdMode::Home);
        assert!(ps_args.is_empty());
        assert_eq!(ps_cwd.as_deref(), Some("~"));

        let (cmd_args, cmd_cwd) = resolve_new_profile_launch("cmd.exe", &[], &NewTabCwdMode::Home);
        assert!(cmd_args.is_empty());
        assert_eq!(cmd_cwd.as_deref(), Some("~"));

        let (wsl_args, wsl_cwd) = resolve_new_profile_launch("wsl.exe", &[], &NewTabCwdMode::Home);
        assert_eq!(wsl_args, vec!["--cd", "~"]);
        assert_eq!(wsl_cwd.as_deref(), Some("~"));

        let (wsl_debian_args, _) = resolve_new_profile_launch(
            "wsl.exe",
            &["-d".to_string(), "Debian".to_string()],
            &NewTabCwdMode::Home,
        );
        assert_eq!(wsl_debian_args, vec!["-d", "Debian", "--cd", "~"]);

        // Explicit --cd in custom WSL profile is preserved without duplicating --cd ~
        let (wsl_custom_args, _) = resolve_new_profile_launch(
            "wsl.exe",
            &["--cd".to_string(), "/tmp".to_string()],
            &NewTabCwdMode::Home,
        );
        assert_eq!(wsl_custom_args, vec!["--cd", "/tmp"]);

        // Generated KDL with cwd="~" and WSL --cd ~ parses cleanly in Zellij 0.46.1
        let cfg = BTreeMap::new();
        let ps_kdl = build_tab_layout_with_cwd(
            "PowerShell",
            "powershell.exe",
            &ps_args,
            ps_cwd.as_deref(),
            DEFAULT_PLUGIN_LOCATION,
            BASE_SIDEBAR_PERCENT,
            &cfg,
        );
        assert!(ps_kdl.contains("cwd=\"~\""));
        assert!(zellij_utils::input::layout::Layout::from_kdl(&ps_kdl, None, None, None).is_ok());

        let wsl_kdl = build_tab_layout_with_cwd(
            "WSL (Ubuntu)",
            "wsl.exe",
            &wsl_args,
            wsl_cwd.as_deref(),
            DEFAULT_PLUGIN_LOCATION,
            BASE_SIDEBAR_PERCENT,
            &cfg,
        );
        assert!(wsl_kdl.contains("args \"--cd\" \"~\""));
        assert!(zellij_utils::input::layout::Layout::from_kdl(&wsl_kdl, None, None, None).is_ok());

        // Inherit and Fixed modes parse cleanly
        assert_eq!(NewTabCwdMode::parse("inherit"), NewTabCwdMode::Inherit);
        assert_eq!(
            NewTabCwdMode::parse(r"C:\work\app\"),
            NewTabCwdMode::Fixed("C:/work/app".to_string())
        );
        assert_eq!(
            resolve_new_profile_launch("powershell.exe", &[], &NewTabCwdMode::Inherit),
            (vec![], None)
        );

        // Opening a profile tab keeps LiveTabMeta clean (no symbolic "~" or "--cd ~" leaked)
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.open_profile_tab(1); // WSL (Ubuntu)
        assert_eq!(plugin.pending_launches.len(), 1);
        assert!(plugin.pending_launches[0].meta.args.is_empty());
        assert!(plugin.pending_launches[0].meta.cwd.is_none());
    }

    #[test]
    fn plugin_location_upgrades_from_tilde_fallback_via_pane_manifest() {
        let mut plugin = VerticalTabsPlugin::default();
        let mut cfg = BTreeMap::new();
        cfg.insert("role".to_string(), "main".to_string());
        cfg.insert(
            "plugin_location".to_string(),
            DEFAULT_PLUGIN_LOCATION.to_string(),
        );
        plugin.apply_configuration(cfg.clone());
        assert!(!plugin.has_concrete_plugin_location());
        assert_eq!(plugin.resolved_plugin_location(), DEFAULT_PLUGIN_LOCATION);

        // PaneUpdate carrying our own plugin slot's concrete Windows path (even with mixed slashes)
        // upgrades plugin_location to the normalized forward-slash concrete path without extra IPC.
        plugin.slots.insert(4, SlotState::new(SlotRole::Main));
        plugin.tabs = vec![make_tab(0, 1, "PowerShell", true)];
        let mut pane = PaneInfo::default();
        pane.id = 4;
        pane.is_plugin = true;
        pane.plugin_url = Some(
            r"file:C:\Users\alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"
                .to_string(),
        );
        let mut panes = std::collections::HashMap::new();
        panes.insert(0, vec![pane]);
        plugin.last_pane_manifest = Some(PaneManifest { panes });
        plugin.apply_cached_pane_manifest();

        assert!(plugin.has_concrete_plugin_location());
        assert_eq!(
            plugin.resolved_plugin_location(),
            "file:C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"
        );

        // Subsequent config with tilde fallback must NOT clobber the concrete resolved path
        plugin.apply_configuration(cfg);
        assert_eq!(
            plugin.resolved_plugin_location(),
            "file:C:/Users/alice/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"
        );

        // Title fallback also works when plugin_url is None
        let mut p2 = PaneInfo::default();
        p2.id = 4;
        p2.is_plugin = true;
        p2.title =
            r"file:D:\Custom\Zellij\data\plugins\vertical-tabs.wasm".to_string();
        assert_eq!(
            extract_plugin_location_from_pane_info(&p2).as_deref(),
            Some("file:D:/Custom/Zellij/data/plugins/vertical-tabs.wasm")
        );
    }

    #[test]
    fn tab_drag_and_drop_reorders_tabs_with_visual_feedback_and_safe_cancel() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.slots.insert(10, SlotState::new(SlotRole::Main));
        plugin.slots.insert(20, SlotState::new(SlotRole::Main));
        for id in [10, 20] {
            if let Some(s) = plugin.slots.get_mut(&id) {
                s.rows = 12;
                s.cols = 24;
            }
        }
        // Layout: Row 0=Ctrl, 1=Sep, 2=Action, 3=Sep, 4=Tab0(id=0), 5=Tab1(id=1), 6=Tab2(id=2)
        // Use 0-based tab IDs matching real Zellij 0.46.1 (where the first tab has tab_id == 0).
        plugin.sync_tabs_with_custom_order(vec![
            make_tab(0, 0, "Alpha", true),
            make_tab(1, 1, "Beta", false),
            make_tab(2, 2, "Gamma", false),
        ]);
        let tab_names = |p: &VerticalTabsPlugin| -> Vec<String> {
            p.tabs.iter().map(|t| t.name.clone()).collect()
        };

        // 1. Plain single click + release on same row must NOT reorder or redraw on release
        assert_eq!(
            plugin.handle_mouse(10, Mouse::LeftClick(4, 4)),
            RenderResponse::All
        );
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Hold(4, 6)),
            RenderResponse::Nothing
        );
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Release(4, 6)),
            RenderResponse::Nothing
        );
        assert_eq!(tab_names(&plugin), vec!["Alpha", "Beta", "Gamma"]);

        // 2. Drag non-active Tab2 (row 6, id=103) up to Tab0 (row 4), even if focus switches
        //    slots (slot 10 -> slot 20) mid-drag.
        assert_eq!(
            plugin.handle_mouse(10, Mouse::LeftClick(6, 4)),
            RenderResponse::All
        );
        assert_eq!(
            plugin.handle_mouse(20, Mouse::Hold(4, 4)),
            RenderResponse::All
        );
        assert!(plugin
            .tab_drag
            .as_ref()
            .is_some_and(|d| d.dragged && d.target_position == 0));

        // Visual feedback: source row shows "↕ ", drop target row shows "▲ "
        let frame = plugin.render_frame_for_slot(12, 24, SlotRole::Main, None);
        assert!(frame.contains("↕ "), "drag source marker must be rendered");
        assert!(
            frame.contains("▲ "),
            "drop target up-arrow marker must be rendered"
        );

        assert_eq!(
            plugin.handle_mouse(20, Mouse::Release(4, 4)),
            RenderResponse::All
        );
        assert!(plugin.tab_drag.is_none());
        assert_eq!(tab_names(&plugin), vec!["Gamma", "Alpha", "Beta"]);
        assert!(plugin.state_dirty);

        // Subsequent TabUpdate from Zellij (still in original server positions 0,1,2 with tab_id=0
        // present) must preserve our custom display order and append any new tab to the end.
        plugin.sync_tabs_with_custom_order(vec![
            make_tab(0, 0, "Alpha", false),
            make_tab(1, 1, "Beta", false),
            make_tab(2, 2, "Gamma", true),
            make_tab(3, 3, "Delta", false),
        ]);
        assert_eq!(tab_names(&plugin), vec!["Gamma", "Alpha", "Beta", "Delta"]);

        // Switching focus to another tab (another TabUpdate) must NOT snap order back
        plugin.sync_tabs_with_custom_order(vec![
            make_tab(0, 0, "Alpha", true),
            make_tab(1, 1, "Beta", false),
            make_tab(2, 2, "Gamma", false),
            make_tab(3, 3, "Delta", false),
        ]);
        assert_eq!(tab_names(&plugin), vec!["Gamma", "Alpha", "Beta", "Delta"]);

        // 3. Drag Gamma (row 4, id=103) below the tab list (empty row 10) -> clamps to last pos (3)
        assert_eq!(
            plugin.handle_mouse(10, Mouse::LeftClick(4, 4)),
            RenderResponse::All
        );
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Hold(10, 4)),
            RenderResponse::All
        );
        let frame_down = plugin.render_frame_for_slot(12, 24, SlotRole::Main, None);
        assert!(
            frame_down.contains("▼ "),
            "drop target down-arrow marker must be rendered"
        );
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Release(10, 4)),
            RenderResponse::All
        );
        assert_eq!(tab_names(&plugin), vec!["Alpha", "Beta", "Delta", "Gamma"]);

        // 4. If user releases outside pane and later hovers back, Hover cancels drag cleanly
        plugin.handle_mouse(10, Mouse::LeftClick(4, 4));
        plugin.handle_mouse(10, Mouse::Hold(6, 4));
        assert!(plugin.tab_drag.as_ref().is_some_and(|d| d.dragged));
        assert_eq!(
            plugin.handle_mouse(10, Mouse::Hover(5, 4)),
            RenderResponse::All
        );
        assert!(plugin.tab_drag.is_none());
        assert_eq!(tab_names(&plugin), vec!["Alpha", "Beta", "Delta", "Gamma"]);
    }

    #[test]
    fn shrink_and_grow_traverse_two_extra_fixed_tiers_before_slim_collapse() {
        let mut plugin = VerticalTabsPlugin::default();
        plugin.ensure_initialized();
        plugin.permissions_granted = true;
        plugin.tabs = vec![TabInfo {
            position: 0,
            tab_id: 1,
            name: "PowerShell".to_string(),
            active: true,
            display_area_columns: 250,
            ..Default::default()
        }];
        plugin.slots.insert(1, SlotState::new(SlotRole::Slim));
        plugin.slots.insert(2, SlotState::new(SlotRole::Narrow));
        plugin.slots.insert(3, SlotState::new(SlotRole::Medium));
        let mut main = SlotState::new_with_base(SlotRole::Main, 8);
        main.cols = 20;
        main.current_steps = 0;
        plugin.slots.insert(4, main);
        for id in [1, 2, 3, 4] {
            plugin.slot_to_tab_id.insert(id, 1);
            if let Some(s) = plugin.slots.get_mut(&id) {
                s.rows = 12;
            }
        }
        plugin.shared_resize_steps = Some(0);
        plugin.shared_main_percent = Some(8);

        assert_eq!(plugin.sidebar_tier, SidebarTier::Main);
        assert_eq!(plugin.active_visible_role(), SlotRole::Main);

        // 1st [-] at Main floor (20 cols) -> Medium (16 cols), NOT collapsed
        assert!(!plugin.shrink_all_main_slots(4));
        assert!(!plugin.collapsed);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Medium);
        assert_eq!(plugin.active_visible_role(), SlotRole::Medium);

        // Medium renders [|<], [-], [+] cleanly
        let medium_frame =
            plugin.render_frame_for_slot(12, MEDIUM_SIDEBAR_WIDTH, SlotRole::Medium, None);
        assert!(medium_frame.contains("[|<]"));
        assert!(medium_frame.contains("[-]"));
        assert!(medium_frame.contains("[+]"));

        // 2nd [-] at Medium (16 cols) -> Narrow (12 cols), NOT collapsed
        assert!(!plugin.shrink_all_main_slots(3));
        assert!(!plugin.collapsed);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Narrow);
        assert_eq!(plugin.active_visible_role(), SlotRole::Narrow);

        // Narrow renders [<], [-], [+] cleanly
        let narrow_frame =
            plugin.render_frame_for_slot(12, NARROW_SIDEBAR_WIDTH, SlotRole::Narrow, None);
        assert!(narrow_frame.contains("[<]"));
        assert!(narrow_frame.contains("[-]"));
        assert!(narrow_frame.contains("[+]"));

        // 3rd [-] at Narrow (12 cols) -> Slim (7 cols, collapsed)
        assert!(plugin.shrink_all_main_slots(2));
        assert!(plugin.collapsed);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Narrow);
        assert_eq!(plugin.active_visible_role(), SlotRole::Slim);

        // [>|] restores last non-collapsed tier (Narrow)
        plugin.set_collapsed(false);
        assert!(!plugin.collapsed);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Narrow);
        assert_eq!(plugin.active_visible_role(), SlotRole::Narrow);

        // [+] from Narrow -> Medium -> Main (floor, step 0) -> Main (step 1, +5%)
        plugin.grow_all_main_slots(2);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Medium);
        assert_eq!(plugin.active_visible_role(), SlotRole::Medium);

        plugin.grow_all_main_slots(3);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Main);
        assert_eq!(plugin.active_visible_role(), SlotRole::Main);
        assert_eq!(plugin.shared_resize_steps, Some(0));

        plugin.grow_all_main_slots(4);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Main);
        assert_eq!(plugin.shared_resize_steps, Some(1));
        assert_eq!(plugin.effective_sidebar_percent(), 13);

        // Ghost clicks on inactive roles (e.g., Main while Medium is active) are ignored
        plugin.switch_to_tier(SidebarTier::Medium, false);
        let main_ctrl = control_bar_layout(content_width(20), false);
        assert_eq!(
            plugin.handle_control_bar_click(4, SlotRole::Main, 20, main_ctrl, main_ctrl.shrink_start),
            RenderResponse::Nothing
        );
        assert_eq!(plugin.sidebar_tier, SidebarTier::Medium);

        // Persisted state preserves width_tier across serialize/parse and apply
        let saved = plugin.build_persisted_state();
        assert_eq!(saved.width_tier, Some(SidebarTier::Medium));
        let kdl = serialize_persisted_state_kdl(&saved);
        assert!(kdl.contains("// width_tier=medium"));
        let parsed = parse_persisted_state_kdl(&kdl);
        assert_eq!(parsed.width_tier, Some(SidebarTier::Medium));

        plugin.sidebar_tier = SidebarTier::Main;
        plugin.apply_loaded_persisted_state(parsed, kdl);
        assert_eq!(plugin.sidebar_tier, SidebarTier::Medium);
    }
}
