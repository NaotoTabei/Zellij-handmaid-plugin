use std::collections::BTreeMap;
use std::fmt::Write as _;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use zellij_tile::prelude::*;

const DEFAULT_SIDEBAR_WIDTH: usize = 24;
const SLIM_SIDEBAR_WIDTH: usize = 7;
const COMPACT_WIDTH_THRESHOLD: usize = 11;
const MIN_SIDEBAR_COLS: usize = 6;
const MAX_SIDEBAR_COLS: usize = 80;
const MIN_SIDEBAR_PERCENT: usize = 5;
const MAX_SIDEBAR_PERCENT: usize = 50;
const MIN_NATIVE_SHRINK_PERCENT: usize = 10;
const MAX_RESIZE_GOAL_STEPS: usize = 12;

const DEFAULT_PLUGIN_LOCATION: &str =
    "file:C:/Users/pjwqd/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm";
const DEFAULT_ELLIPSIS: &str = "…";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotRole {
    Main,
    Slim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenameState {
    slot_id: SlotId,
    tab_id: u64,
    tab_position: usize,
    buffer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResizeGoal {
    target_cols: usize,
    direction: Resize,
    prev_cols: usize,
    steps_left: usize,
}

#[derive(Debug, Clone)]
struct SlotState {
    role: SlotRole,
    rows: usize,
    cols: usize,
    hover: Option<(usize, usize)>,
    resize_goal: Option<ResizeGoal>,
    observed_step_cols: Option<usize>,
    initial_width_fitted: bool,
}

impl SlotState {
    fn new(role: SlotRole) -> Self {
        Self {
            role,
            rows: 24,
            cols: match role {
                SlotRole::Slim => SLIM_SIDEBAR_WIDTH,
                SlotRole::Main => DEFAULT_SIDEBAR_WIDTH,
            },
            hover: None,
            resize_goal: None,
            observed_step_cols: None,
            initial_width_fitted: false,
        }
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
    collapsed: bool,
    plugin_location: Option<String>,
    raw_config: BTreeMap<String, String>,
    config_loaded: bool,
    wheel_mode: WheelMode,
    ellipsis: String,

    slots: BTreeMap<SlotId, SlotState>,
    dropdown_open: bool,
    scroll_offset: usize,

    permissions_granted: bool,
    last_active_tab_id: Option<usize>,
    renaming: Option<RenameState>,
}

register_shared_plugin!(VerticalTabsPlugin);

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
        if self.default_profile_idx >= self.profiles.len() {
            self.default_profile_idx = 0;
        }
    }

    fn apply_configuration(&mut self, configuration: BTreeMap<String, String>) {
        self.raw_config = configuration.clone();
        self.config_loaded = true;
        self.profiles = parse_profiles(&configuration);

        self.sidebar_width = configuration
            .get("sidebar_width")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&w| w >= MIN_SIDEBAR_COLS)
            .unwrap_or(DEFAULT_SIDEBAR_WIDTH);

        self.wheel_mode = configuration
            .get("wheel_mode")
            .map(|v| WheelMode::parse(v))
            .unwrap_or_default();

        self.ellipsis = configuration
            .get("ellipsis")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_ELLIPSIS.to_string());

        if let Some(loc) = configuration
            .get("plugin_location")
            .map(|v| normalize_plugin_location(v))
            .filter(|v| !v.is_empty())
        {
            self.plugin_location = Some(loc);
        }

        self.default_profile_idx = resolve_default_profile_index(
            configuration.get("default_profile").map(|s| s.as_str()),
            &self.profiles,
        );
    }

    fn resolved_plugin_location(&self) -> String {
        self.plugin_location
            .clone()
            .unwrap_or_else(|| DEFAULT_PLUGIN_LOCATION.to_string())
    }

    fn discover_self_location_if_needed(&mut self) {
        if self.plugin_location.is_some() {
            return;
        }
        for &slot_id in self.slots.keys() {
            if let Some(pane_info) = get_pane_info(PaneId::Plugin(slot_id)) {
                if let Some(url) = pane_info.plugin_url {
                    let normalized = normalize_plugin_location(&url);
                    if !normalized.is_empty() {
                        self.plugin_location = Some(normalized);
                        return;
                    }
                }
            }
        }
    }

    fn sync_slot_collapsed(&self, slot_id: SlotId) {
        let Some(slot) = self.slots.get(&slot_id) else {
            return;
        };
        let should_collapse = match slot.role {
            SlotRole::Main => self.collapsed,
            SlotRole::Slim => !self.collapsed,
        };
        let _ = set_collapsed_slot(slot_id, should_collapse);
    }

    fn sync_all_slots_collapsed(&self) {
        // Expand the target visible role first, then collapse the hidden role to avoid flicker
        for (&slot_id, slot) in &self.slots {
            let should_show = match slot.role {
                SlotRole::Main => !self.collapsed,
                SlotRole::Slim => self.collapsed,
            };
            if should_show {
                let _ = set_collapsed_slot(slot_id, false);
            }
        }
        for (&slot_id, slot) in &self.slots {
            let should_hide = match slot.role {
                SlotRole::Main => self.collapsed,
                SlotRole::Slim => !self.collapsed,
            };
            if should_hide {
                let _ = set_collapsed_slot(slot_id, true);
            }
        }
    }

    fn sync_all_slots_unselectable(&self) {
        let rename_slot = self.renaming.as_ref().map(|r| r.slot_id);
        for &slot_id in self.slots.keys() {
            if Some(slot_id) != rename_slot {
                let _ = set_selectable_slot(slot_id, false);
            }
        }
    }

    fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = collapsed;
        self.dropdown_open = false;
        for slot in self.slots.values_mut() {
            slot.resize_goal = None;
            slot.hover = None;
        }
        self.sync_all_slots_collapsed();
        if self.permissions_granted {
            self.sync_all_slots_unselectable();
            move_focus(Direction::Right);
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

    fn send_resize_step(&self, slot_id: SlotId, resize: Resize) {
        let strategy = ResizeStrategy {
            resize,
            direction: Some(Direction::Right),
            invert_on_boundaries: false,
        };
        resize_pane_with_id(strategy, PaneId::Plugin(slot_id));
    }

    fn start_resize_toward(&mut self, slot_id: SlotId, target_cols: usize) {
        let screen_cols = self.screen_cols();
        let max_cols = self.max_allowed_width();
        let Some(slot) = self.slots.get_mut(&slot_id) else {
            return;
        };
        if slot.role != SlotRole::Main {
            return;
        }
        let cols = slot.cols;
        let clamped_target = target_cols.clamp(MIN_SIDEBAR_COLS, max_cols);
        let step = slot
            .observed_step_cols
            .unwrap_or_else(|| estimate_resize_step(screen_cols))
            .max(1);

        let Some(direction) = should_take_step_toward(cols, clamped_target, step) else {
            slot.resize_goal = None;
            return;
        };

        slot.resize_goal = Some(ResizeGoal {
            target_cols: clamped_target,
            direction,
            prev_cols: cols,
            steps_left: MAX_RESIZE_GOAL_STEPS.saturating_sub(1),
        });
        self.send_resize_step(slot_id, direction);
    }

    fn advance_resize_goal_on_render(&mut self, slot_id: SlotId, cols: usize) {
        let screen_cols = self.screen_cols();
        let next_step = {
            let Some(slot) = self.slots.get_mut(&slot_id) else {
                return;
            };
            let Some(mut goal) = slot.resize_goal else {
                return;
            };
            if cols == goal.prev_cols || goal.steps_left == 0 {
                slot.resize_goal = None;
                return;
            }
            let step = slot
                .observed_step_cols
                .unwrap_or_else(|| estimate_resize_step(screen_cols))
                .max(1);
            let next_dir = should_take_step_toward(cols, goal.target_cols, step);
            if next_dir == Some(goal.direction) {
                goal.prev_cols = cols;
                goal.steps_left = goal.steps_left.saturating_sub(1);
                slot.resize_goal = Some(goal);
                Some(goal.direction)
            } else {
                slot.resize_goal = None;
                None
            }
        };

        if let Some(dir) = next_step {
            self.send_resize_step(slot_id, dir);
        }
    }

    fn maybe_fit_initial_width(&mut self, slot_id: SlotId, cols: usize) {
        if !self.permissions_granted || cols == 0 || !self.has_known_screen_cols() {
            return;
        }
        let should_fit = self
            .slots
            .get(&slot_id)
            .is_some_and(|s| s.role == SlotRole::Main && !s.initial_width_fitted);
        if !should_fit {
            return;
        }
        if let Some(slot) = self.slots.get_mut(&slot_id) {
            slot.initial_width_fitted = true;
        }
        if !self.collapsed {
            self.start_resize_toward(slot_id, self.sidebar_width);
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

        let list_rows = rows.saturating_sub(plan_rows.len() + reserved_bottom);
        let window = compute_tab_window(self.tabs.len(), list_rows, self.scroll_offset);
        let is_overflowing = self.tabs.len() > list_rows && list_rows > 0;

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
            let tab_idx = window.scroll_offset + offset;
            if tab_idx < self.tabs.len() && plan_rows.len() + reserved_bottom < rows {
                plan_rows.push(RowKind::TabItem {
                    tab_idx,
                    close_start_col,
                    close_end_col,
                });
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
        if let Some(active_idx) = self.active_tab_index() {
            self.scroll_offset = adjust_scroll_for_active(
                self.tabs.len(),
                plan.list_rows,
                self.scroll_offset,
                active_idx,
            );
        } else {
            self.scroll_offset =
                clamp_scroll_offset(self.tabs.len(), plan.list_rows, self.scroll_offset);
        }
    }

    fn ensure_active_visible_for_any_slot(&mut self) {
        let preferred_role = if self.collapsed {
            SlotRole::Slim
        } else {
            SlotRole::Main
        };
        let dims = self
            .slots
            .values()
            .find(|s| s.role == preferred_role && s.rows > 0)
            .or_else(|| self.slots.values().find(|s| s.rows > 0))
            .map(|s| {
                (
                    s.rows,
                    s.cols,
                    s.role == SlotRole::Slim || s.cols <= COMPACT_WIDTH_THRESHOLD,
                )
            })
            .unwrap_or((24, DEFAULT_SIDEBAR_WIDTH, self.collapsed));
        self.ensure_active_visible(dims.0, dims.1, dims.2);
    }

    fn open_profile_tab(&mut self, profile_idx: usize) {
        self.ensure_initialized();
        let Some(profile) = self.profiles.get(profile_idx).cloned() else {
            return;
        };
        self.dropdown_open = false;

        let plugin_location = self.resolved_plugin_location();
        let current_cols = self.active_main_width();
        let screen_cols = self.screen_cols();
        let width_percent = width_to_percent(current_cols, screen_cols);

        let mut next_config = self.raw_config.clone();
        next_config.insert("role".to_string(), "main".to_string());
        next_config.insert("sidebar_width".to_string(), current_cols.to_string());

        let kdl = build_new_tab_layout(&profile, &plugin_location, width_percent, &next_config);
        let _created = new_tabs_with_layout(&kdl);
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
        let _ = set_selectable_slot(slot_id, true);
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
            let _ = set_selectable_slot(state.slot_id, false);
        }
        move_focus(Direction::Right);
    }

    fn handle_mouse(&mut self, slot_id: SlotId, mouse: Mouse) -> RenderResponse {
        let Some(slot_snapshot) = self.slots.get(&slot_id).cloned() else {
            return RenderResponse::Nothing;
        };
        let rows = slot_snapshot.rows.max(1);
        let cols = slot_snapshot.cols.max(1);
        let is_slim = slot_snapshot.role == SlotRole::Slim;
        let compact = is_slim || cols <= COMPACT_WIDTH_THRESHOLD;
        let plan = self.compute_layout(rows, cols, compact);

        match mouse {
            Mouse::Hover(line, col) => {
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
                if changed {
                    RenderResponse::Slots(vec![slot_id])
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::LeftClick(line, col) => {
                if line < 0 {
                    return RenderResponse::Nothing;
                }
                if self.renaming.is_some() {
                    self.finish_rename(false);
                    return RenderResponse::All;
                }
                if let Some(slot) = self.slots.get_mut(&slot_id) {
                    slot.resize_goal = None;
                }

                let row = line as usize;
                let Some(kind) = plan.rows.get(row).cloned() else {
                    return RenderResponse::Nothing;
                };
                match kind {
                    RowKind::ControlBar(ctrl) => {
                        self.dropdown_open = false;
                        if ctrl.toggle_end > ctrl.toggle_start
                            && col >= ctrl.toggle_start
                            && col < ctrl.toggle_end
                        {
                            self.set_collapsed(!self.collapsed);
                            RenderResponse::All
                        } else if !is_slim
                            && ctrl.shrink_end > ctrl.shrink_start
                            && col >= ctrl.shrink_start
                            && col < ctrl.shrink_end
                        {
                            let screen_cols = self.screen_cols();
                            if !can_shrink_natively(cols, screen_cols) && self.has_slim_peer() {
                                self.set_collapsed(true);
                                RenderResponse::All
                            } else {
                                self.send_resize_step(slot_id, Resize::Decrease);
                                RenderResponse::Slots(vec![slot_id])
                            }
                        } else if !is_slim
                            && ctrl.grow_end > ctrl.grow_start
                            && col >= ctrl.grow_start
                            && col < ctrl.grow_end
                        {
                            if cols < self.max_allowed_width() {
                                self.send_resize_step(slot_id, Resize::Increase);
                            }
                            RenderResponse::Slots(vec![slot_id])
                        } else {
                            RenderResponse::Nothing
                        }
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
                            self.tabs.len(),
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
                        } else {
                            switch_tab_to((tab.position + 1) as u32);
                        }
                        RenderResponse::All
                    }
                    RowKind::Separator | RowKind::Hint | RowKind::Empty => {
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
            Mouse::DoubleClick(line, col) => {
                if line < 0 || is_slim {
                    return RenderResponse::Nothing;
                }
                if self.try_start_rename_at(slot_id, &plan, line as usize, col) {
                    RenderResponse::All
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::RightClick(line, col) => {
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
                    go_to_previous_tab();
                    RenderResponse::Nothing
                } else {
                    RenderResponse::Nothing
                }
            }
            Mouse::ScrollDown(_) => {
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
                        self.tabs.len(),
                        plan.list_rows,
                        self.scroll_offset.saturating_add(1),
                    );
                    if self.scroll_offset != prev {
                        RenderResponse::All
                    } else {
                        RenderResponse::Nothing
                    }
                } else if self.wheel_mode != WheelMode::Scroll && self.tabs.len() > 1 {
                    go_to_next_tab();
                    RenderResponse::Nothing
                } else {
                    RenderResponse::Nothing
                }
            }
            _ => RenderResponse::Nothing,
        }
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
            let mut changed = self.dropdown_open;
            self.dropdown_open = false;
            for slot in self.slots.values_mut() {
                if slot.resize_goal.is_some() {
                    changed = true;
                }
                slot.resize_goal = None;
            }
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

    fn render_frame_for_slot(
        &self,
        rows: usize,
        cols: usize,
        role: SlotRole,
        hover: Option<(usize, usize)>,
    ) -> String {
        if rows == 0 || cols == 0 {
            return String::new();
        }

        let compact = role == SlotRole::Slim || cols <= COMPACT_WIDTH_THRESHOLD;
        let plan = self.compute_layout(rows, cols, compact);
        let has_border = cols >= 2;
        let inner_cols = content_width(cols);

        let mut out = String::with_capacity(rows * (cols + 32));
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
                    self.write_tab_row(
                        &mut out,
                        row_idx,
                        inner_cols,
                        *tab_idx,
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
                let border_ch = if matches!(kind, RowKind::Separator) {
                    '┤'
                } else {
                    '│'
                };
                let _ = write!(out, "{}{}{}", RESET, FG_BORDER, border_ch);
            }
            out.push_str(RESET);
        }
        out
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

        let left_pad = ctrl.toggle_start;
        let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(left_pad));
        if hover_toggle {
            let _ = write!(
                out,
                "{}{}{}{}",
                BG_BTN_ACTIVE, BOLD, FG_BRIGHT, toggle_label
            );
        } else {
            let _ = write!(out, "{}{}{}", BG_BTN, FG_ACCENT, toggle_label);
        }

        if ctrl.shrink_end > ctrl.shrink_start && ctrl.grow_end > ctrl.grow_start {
            let mid_gap = ctrl.shrink_start.saturating_sub(ctrl.toggle_end);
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

            let between = ctrl.grow_start.saturating_sub(ctrl.shrink_end);
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(between));

            if hover_grow {
                let _ = write!(out, "{}{}{}{}", BG_BTN_ACTIVE, BOLD, FG_BRIGHT, grow_label);
            } else {
                let _ = write!(out, "{}{}{}", BG_BTN, FG_TEXT, grow_label);
            }

            let tail = inner_cols.saturating_sub(ctrl.grow_end);
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(tail));
        } else {
            let tail = inner_cols.saturating_sub(ctrl.toggle_end);
            let _ = write!(out, "{}{}", BG_HEADER, " ".repeat(tail));
        }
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
    ) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            out.push_str(&" ".repeat(inner_cols));
            return;
        };

        // Inline rename rendering
        if let Some(ref rename) = self.renaming {
            let matches = (rename.tab_id > 0 && rename.tab_id == tab.tab_id as u64)
                || (rename.tab_id == 0 && rename.tab_position == tab.position);
            if matches {
                let prefix = "> ";
                let available = inner_cols.saturating_sub(display_width(prefix) + 1);
                let visible_buf = tail_to_width(&rename.buffer, available);
                let line = pad_to_width(&format!("{prefix}{visible_buf}_"), inner_cols);
                let _ = write!(out, "{}{}{}{}", BG_RENAME, BOLD, FG_BRIGHT, line);
                return;
            }
        }

        let hovered_col = hover.filter(|(r, _)| *r == row_idx).map(|(_, c)| c);
        let hovered_row = hovered_col.is_some();
        let tab_num = tab.position + 1;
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
            if tab.active {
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
            return;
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
            EventType::Mouse,
            EventType::Key,
            EventType::PermissionRequestResult,
        ]);
    }

    fn slot_added(&mut self, slot: Slot) {
        self.ensure_initialized();
        let role = if slot
            .configuration
            .get("role")
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("slim"))
        {
            SlotRole::Slim
        } else {
            SlotRole::Main
        };

        if role == SlotRole::Main {
            let has_profile_cfg = slot
                .configuration
                .keys()
                .any(|k| k.starts_with("profile_") || k == "profiles");
            if !self.config_loaded || has_profile_cfg {
                self.apply_configuration(slot.configuration.clone());
            }
        }

        self.slots.insert(slot.id, SlotState::new(role));
        self.sync_slot_collapsed(slot.id);
        if self.permissions_granted {
            let _ = set_selectable_slot(slot.id, false);
        }
    }

    fn slot_removed(&mut self, slot_id: SlotId) {
        self.slots.remove(&slot_id);
        if self.renaming.as_ref().is_some_and(|r| r.slot_id == slot_id) {
            self.renaming = None;
        }
    }

    fn pipe(&mut self, pipe_message: PipeMessage, _context: EventContext) -> RenderResponse {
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
                if let Some(&main_id) = self
                    .slots
                    .iter()
                    .find(|(_, s)| s.role == SlotRole::Main)
                    .map(|(id, _)| id)
                {
                    if self.collapsed {
                        self.set_collapsed(false);
                    }
                    self.send_resize_step(main_id, Resize::Increase);
                }
                RenderResponse::All
            }
            "vtabs_shrink" => {
                if let Some(&main_id) = self
                    .slots
                    .iter()
                    .find(|(_, s)| s.role == SlotRole::Main)
                    .map(|(id, _)| id)
                {
                    let cols = self.slots[&main_id].cols;
                    if !can_shrink_natively(cols, self.screen_cols()) && self.has_slim_peer() {
                        self.set_collapsed(true);
                    } else {
                        self.send_resize_step(main_id, Resize::Decrease);
                    }
                }
                RenderResponse::All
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
                    let main_slots: Vec<(SlotId, usize)> = self
                        .slots
                        .iter()
                        .filter(|(_, s)| s.role == SlotRole::Main && s.cols > 0)
                        .map(|(&id, s)| (id, s.cols))
                        .collect();
                    for (id, cols) in main_slots {
                        self.maybe_fit_initial_width(id, cols);
                    }
                    RenderResponse::All
                }
                PermissionStatus::Denied => {
                    self.permissions_granted = false;
                    RenderResponse::All
                }
            },
            Event::TabUpdate(mut tab_info) => {
                tab_info.sort_by_key(|t| t.position);
                let new_active_id = tab_info.iter().find(|t| t.active).map(|t| t.tab_id);
                let active_changed = new_active_id != self.last_active_tab_id;
                let count_changed = tab_info.len() != self.tabs.len();

                self.tabs = tab_info;
                self.last_active_tab_id = new_active_id;

                if !self.permissions_granted {
                    self.permissions_granted = true;
                    self.discover_self_location_if_needed();
                    self.sync_all_slots_collapsed();
                    self.sync_all_slots_unselectable();
                }

                let main_slots: Vec<(SlotId, usize)> = self
                    .slots
                    .iter()
                    .filter(|(_, s)| s.role == SlotRole::Main && s.cols > 0)
                    .map(|(&id, s)| (id, s.cols))
                    .collect();
                for (id, cols) in main_slots {
                    self.maybe_fit_initial_width(id, cols);
                }

                if active_changed || count_changed {
                    self.ensure_active_visible_for_any_slot();
                }
                RenderResponse::All
            }
            Event::Mouse(mouse) => {
                let Some(slot_id) = context.slot_id else {
                    return RenderResponse::Nothing;
                };
                self.handle_mouse(slot_id, mouse)
            }
            Event::Key(key) => self.handle_key(key),
            _ => RenderResponse::Nothing,
        }
    }

    fn render(&mut self, rows: usize, cols: usize, slot_id: SlotId, _client_id: ClientId) {
        self.ensure_initialized();
        let (role, hover, dims_changed) = {
            let slot = self
                .slots
                .entry(slot_id)
                .or_insert_with(|| SlotState::new(SlotRole::Main));
            let prev_cols = slot.cols;
            let dims_changed = rows != slot.rows || cols != slot.cols;
            slot.rows = rows;
            slot.cols = cols;

            if prev_cols > 0 && cols > 0 && cols != prev_cols {
                let delta = cols.abs_diff(prev_cols);
                if delta >= 2 {
                    slot.observed_step_cols = Some(delta);
                }
            }
            (slot.role, slot.hover, dims_changed)
        };

        if role == SlotRole::Main {
            self.maybe_fit_initial_width(slot_id, cols);
            self.advance_resize_goal_on_render(slot_id, cols);
        }

        let compact = role == SlotRole::Slim || cols <= COMPACT_WIDTH_THRESHOLD;
        if dims_changed {
            self.ensure_active_visible(rows, cols, compact);
        } else {
            let plan = self.compute_layout(rows, cols, compact);
            self.scroll_offset =
                clamp_scroll_offset(self.tabs.len(), plan.list_rows, self.scroll_offset);
        }

        let frame = self.render_frame_for_slot(rows, cols, role, hover);
        print!("{frame}");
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
        if is_windows_drive_path(without_leading) {
            return format!("file:{without_leading}");
        }
        return format!("file:{slashes}");
    }
    trimmed.to_string()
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

fn build_new_tab_layout(
    profile: &Profile,
    plugin_location: &str,
    sidebar_percent: usize,
    plugin_config: &BTreeMap<String, String>,
) -> String {
    let pct = sidebar_percent.clamp(MIN_SIDEBAR_PERCENT, MAX_SIDEBAR_PERCENT);
    let escaped_tab_name = escape_kdl_string(&profile.name);
    let escaped_command = escape_kdl_string(&profile.command);

    let mut slim_cfg = BTreeMap::new();
    slim_cfg.insert("role".to_string(), "slim".to_string());
    let slim_block = format_plugin_block(plugin_location, &slim_cfg, "                ");

    let mut main_cfg = plugin_config.clone();
    main_cfg.insert("role".to_string(), "main".to_string());
    let main_block = format_plugin_block(plugin_location, &main_cfg, "                ");

    let terminal_pane = if profile.args.is_empty() {
        format!("            pane command=\"{escaped_command}\" close_on_exit=true focus=true")
    } else {
        let escaped_args: Vec<String> = profile
            .args
            .iter()
            .map(|a| format!("\"{}\"", escape_kdl_string(a)))
            .collect();
        format!(
            "            pane command=\"{escaped_command}\" close_on_exit=true focus=true {{\n                args {}\n            }}",
            escaped_args.join(" ")
        )
    };

    format!(
        "layout {{\n    tab name=\"{escaped_tab_name}\" focus=true {{\n        pane split_direction=\"vertical\" {{\n            pane size={SLIM_SIDEBAR_WIDTH} borderless=true {{\n{slim_block}\n            }}\n            pane size=\"{pct}%\" borderless=true {{\n{main_block}\n            }}\n{terminal_pane}\n        }}\n    }}\n}}\n"
    )
}

// ---------------------------------------------------------------------------
// Native Resize Step & Layout Geometry Helpers
// ---------------------------------------------------------------------------

fn estimate_resize_step(screen_cols: usize) -> usize {
    let effective = screen_cols.max(40);
    ((effective as f64) * 0.05).round().max(2.0) as usize
}

fn width_to_percent(width_cols: usize, screen_cols: usize) -> usize {
    if screen_cols == 0 {
        return 8;
    }
    let rounded = (width_cols.saturating_mul(100) + screen_cols / 2) / screen_cols;
    rounded.clamp(MIN_SIDEBAR_PERCENT, MAX_SIDEBAR_PERCENT)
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

fn control_bar_layout(inner_cols: usize, compact: bool) -> ControlBarLayout {
    if compact {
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

    if inner_cols >= 16 {
        // " [|<] ... [-] [+] "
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
    } else {
        let btn_w = 3usize.min(inner_cols);
        ControlBarLayout {
            toggle_start: 0,
            toggle_end: btn_w,
            shrink_start: 0,
            shrink_end: 0,
            grow_start: 0,
            grow_end: 0,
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
            r"file:C:\Users\pjwqd\AppData\Roaming\Zellij\data\plugins\vertical-tabs.wasm",
            "file:/C:/Users/pjwqd/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
            "file:///C:/Users/pjwqd/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
            "file:C:/Users/pjwqd/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm",
        ];
        for raw in inputs {
            let norm = normalize_plugin_location(raw);
            assert_eq!(
                norm,
                "file:C:/Users/pjwqd/AppData/Roaming/Zellij/data/plugins/vertical-tabs.wasm"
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
        assert_eq!(split.children.len(), 3);

        let slim = &split.children[0];
        assert_eq!(slim.split_size, Some(SplitSize::Fixed(SLIM_SIDEBAR_WIDTH)));
        assert_eq!(slim.borderless, Some(true));
        assert!(matches!(slim.run, Some(Run::Plugin(_))));

        let main = &split.children[1];
        assert_eq!(main.split_size, Some(SplitSize::Percent(8)));
        assert_eq!(main.borderless, Some(true));
        assert!(matches!(main.run, Some(Run::Plugin(_))));

        let main_pane = &split.children[2];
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
}
