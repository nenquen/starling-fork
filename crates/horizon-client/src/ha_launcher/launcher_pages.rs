use super::*;
use crate::ha_launcher::catalog::SettingsCategory;
use crate::ha_launcher::client::{
    android_display::DisplayOption,
    osk::Output,
    ui_theme::{Icon, color},
};
#[path = "display_settings.rs"]
mod display_settings;
use crate::ha_launcher::game::Renderer;
use std::sync::atomic::Ordering;
use winit::{
    event::{KeyEvent, Touch},
    keyboard::{KeyCode, PhysicalKey},
};

thread_local! {
    static ACTIVE_SLIDER_DRAG: std::cell::Cell<Option<(Action, f32, f32)>> = const { std::cell::Cell::new(None) };
    static SLIDER_TRACK_TARGETS: std::cell::RefCell<Vec<([f32; 4], Action, f32, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Centralized dynamic theme accessors backed by `crate::ha_launcher::client::ui_theme::active_theme()`.
#[inline]
fn my3_bg() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().bg_solid
}
#[inline]
fn my3_surface() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface
}
#[inline]
fn my3_card_bg() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface_dim
}
#[inline]
fn my3_card_border() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().border
}
#[inline]
fn my3_surface_high() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface_bright
}
#[inline]
fn my3_border() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().border
}
#[inline]
fn my3_nav_active() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface_selected
}
#[inline]
fn my3_accent() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().accent
}
#[inline]
fn my3_accent_soft() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().accent_soft
}
#[inline]
fn my3_on_accent() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().on_accent
}
#[inline]
fn my3_track() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface_dim
}
#[inline]
fn my3_pause_bg() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().surface_bright
}
#[inline]
fn my3_cancel_bg() -> u32 {
    color::with_alpha(
        crate::ha_launcher::client::ui_theme::active_theme().danger,
        0.28,
    )
}
#[inline]
fn my3_text() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().text_primary
}
#[inline]
fn my3_muted() -> u32 {
    crate::ha_launcher::client::ui_theme::active_theme().text_muted
}

/// The camera cutout's insets in physical px (left, top, right, bottom), as StarlingActivity
/// reports them. The game shrinks its window out of the cutout or pads its touch controls by
/// these; the launcher pads its whole frame by them instead, so no button is drawn (or hit)
/// under the front camera or the status bar.
fn safe_insets_px() -> [u32; 4] {
    #[cfg(target_os = "android")]
    {
        crate::android::safe_insets()
    }
    #[cfg(not(target_os = "android"))]
    {
        [0; 4]
    }
}

fn safe_insets_dp(density: f32) -> [f32; 4] {
    let d = density.max(0.001);
    safe_insets_px().map(|px| px as f32 / d)
}

/// Every profile id that exists: 0 (the game folder itself), the selected one, and each
/// `profiles/profile-N` folder (the chooser's rule, for the home grid's cards).
fn launcher_profiles(home: &std::path::Path, current: u32) -> Vec<u32> {
    let mut ids = vec![0, current];
    if let Ok(entries) = std::fs::read_dir(home.join("profiles")) {
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("profile-"))
                .and_then(|n| n.parse::<u32>().ok())
            {
                ids.push(id);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Smooth 60fps UI animation state across navigation, pages, accordions, theme previews, progress bars, and modals.
/// Automatically respects `motion::reduced_motion()` on low-end Android hardware.
pub(crate) struct AnimState {
    pub last_tick: std::time::Instant,
    pub last_page: Page,
    pub last_category: SettingsCategory,
    pub last_has_modal: bool,
    pub nav_pill_y: f32,
    pub target_nav_y: f32,
    pub page_fade: f32,
    pub page_slide: f32,
    pub progress_smooth: f32,
    pub modal_anim: f32,
    pub shimmer_phase: f32,
    pub section_expand: [f32; 3],
    pub theme_pulse: f32,
    pub intro_start: Option<std::time::Instant>,
    pub intro_elapsed: f32,
    pub intro_done: bool,
}

impl Default for AnimState {
    fn default() -> Self {
        Self {
            last_tick: std::time::Instant::now(),
            last_page: Page::Play,
            last_category: SettingsCategory::Overview,
            last_has_modal: false,
            nav_pill_y: 62.0,
            target_nav_y: 62.0,
            page_fade: 1.0,
            page_slide: 0.0,
            progress_smooth: 0.0,
            modal_anim: 0.0,
            shimmer_phase: 0.0,
            section_expand: [0.0; 3],
            theme_pulse: 1.0,
            intro_start: None,
            intro_elapsed: 0.0,
            intro_done: false,
        }
    }
}

impl AnimState {
    pub fn step(
        &mut self,
        page: Page,
        category: SettingsCategory,
        target_nav_y: f32,
        has_modal: bool,
        sections: [bool; 3],
    ) {
        let now = std::time::Instant::now();
        let intro_t0 = *self.intro_start.get_or_insert(now);
        self.intro_elapsed = now.duration_since(intro_t0).as_secs_f32();
        let raw_dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.08);
        self.last_tick = now;
        self.target_nav_y = target_nav_y;

        // Animations are off: every state snaps to its target, so nothing keeps the
        // redraw loop (and the GPU) busy between interactions.
        self.intro_done = true;
        self.last_page = page;
        self.last_category = category;
        self.last_has_modal = has_modal;
        self.nav_pill_y = target_nav_y;
        self.page_fade = 1.0;
        self.page_slide = 0.0;
        self.modal_anim = if has_modal { 1.0 } else { 0.0 };
        self.theme_pulse = 1.0;
        self.shimmer_phase = 0.0;
        let _ = raw_dt;
        for i in 0..3 {
            self.section_expand[i] = if sections[i] { 1.0 } else { 0.0 };
        }
    }

    pub fn trigger_page_transition(&mut self) {}

    pub fn trigger_theme_pulse(&mut self) {}

    pub fn is_active(&self) -> bool {
        false
    }
}

/// An account key (a profile UUID, `ely<uuid>` or `offline:<name>`) in fixed storage, so
/// `Action` stays `Copy` on the hot touch path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PlayerKey {
    bytes: [u8; 40],
    len: u8,
}
impl PlayerKey {
    pub(super) fn new(key: &str) -> Self {
        let mut bytes = [0u8; 40];
        let len = key.len().min(bytes.len());
        bytes[..len].copy_from_slice(&key.as_bytes()[..len]);
        Self { bytes, len: len as u8 }
    }
    pub(super) fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Page(Page),
    SettingsCat(SettingsCategory),
    Play,
    SelectAndPlay(u32),
    ChooseSetupDestination(bool),
    PauseInstall,
    CancelInstall,
    PauseCatalogDownload,
    CancelCatalogDownload,
    Search,
    ShaderSource(crate::ha_launcher::shader_catalog::Origin),
    ModSource(crate::ha_launcher::shader_catalog::Origin),
    Field(&'static str),
    FinishNameEdit,
    Install(usize),
    OpenProject(usize),
    OpenBundledProject(&'static str),
    CloseProjectModal,
    SelectModalVersion(usize),
    InstallModalProject,
    Import(crate::ha_launcher::client::content_files::Kind),
    OpenFolder(crate::ha_launcher::client::content_files::Kind),
    ToggleSection(usize),
    ToggleLocal(usize),
    DeleteLocal(usize),
    ConfirmDeleteLocal,
    ConfirmExit,
    Next,
    Previous,
    Profile,
    Logs,
    RecordPerformance,
    ExportPerformance,
    ExportDiagnostics,
    Account,
    AddAccount,
    SignIn,
    ElySignIn,
    MicrosoftAccount,
    OfflineAccount,
    SubmitEly,
    SavedAccounts,
    SavedPage(bool),
    SelectPlayer(PlayerKey),
    DeletePlayer(PlayerKey),
    RefreshPlayer(PlayerKey),
    CopyPlayerUuid(PlayerKey),
    AccountMenu(PlayerKey),
    ConfirmDeletePlayer(PlayerKey),
    CloseAccountMenu,
    SelectOffline,
    DeviceSignIn,
    CopyLoginCode,
    CancelLogin,
    ReviewApp,
    Repository,
    SignOut,
    LoginLink,
    CloseLogin,
    Renderer,
    RenderScale,
    ChooseRenderScale(crate::ha_launcher::display::RenderScale),
    UiScale,
    ChooseUiScale(u32),
    GameDisplay(DisplayOption),
    InputHost,
    ChooseInputHost(crate::ha_launcher::catalog::InputHost),
    ChooseDisplay(DisplayOption, i32),
    ChooseRenderer(crate::ha_launcher::catalog::RendererMode),
    ChooseProfile(u32),
    /// Starling: a profile's Delete, then its confirmation (the profile's folder goes).
    DeleteProfile(u32),
    ConfirmDeleteProfile(u32),
    Dismiss,
    Immersive,
    DisplayMarginDelta(DisplayOption, i32),
    DisplayHz,
    ChooseDisplayHz(u16),
    CacheBudget,
    ChooseCacheBudget(u32),
    ToggleBundled(&'static str),
    WorldFiles,
    GameFiles,
    WorkerLimit,
    ChooseWorkerLimit(u32),
    PerformanceHints,
    GpuProfile,
    // Video settings actions (options.txt)
    RenderScaleDelta(i32),
    RenderDistDelta(i32),
    SimDistDelta(i32),
    CycleMaxFps,
    CycleGraphicsPreset,
    ToggleVsync,
    ToggleSmoothLighting,
    CycleClouds,
    ToggleMenuBlur,
    FovDelta(f32),
    // Animation & Diagnostics Modal actions
    ToggleLauncherAnimations,
    ToggleOpenDirectly,
    ToggleGameAnimations,
    CloseDiagnosticsSummary,
    OpenReportsFolder,
    // Experimental settings actions
    ToggleSuperPerf,
    ToggleBatteryPerf,
    ToggleMaxFpsMode,
    ToggleZeroLatencyTouch,
    ToggleFastChunkUpload,
    ToggleExperimentalLeaves,
    // Controls & Control Editor actions
    OpenControlEditor,
    CloseControlEditor,
    ControlProfileChooser,
    ChooseControlProfile(u32),
    SaveControlProfileAsNew,
    ExportControlProfile,
    ImportControlProfile,
    MouseSensDelta(f32),
    TouchSensDelta(f32),
    VirtualMouseSpeedDelta(f32),
    ButtonScaleDelta(f32),
    ToggleControlScheme,
    SelectControlMode(crate::ha_launcher::client::touch::ControlStyle),
    CopyActivePreset,
    EditActivePresetMeta,
    ToggleSplitControls,
    ToggleSprintLatch,
    ToggleLeftHanded,
    ToggleInvertY,
    ToggleGyro,
    GyroSensDelta(f32),
    ToggleVirtualMouseEnabled,
    PointerSizeDelta(f32),
    CycleJoystickZone,
    ToggleTouchVibrate,
    ToggleTouchUiVibrate,
    ToggleControlHub,
    ToggleAutoJump,
    ToggleInventoryControls,
    // Theme customization actions (Settings -> Launcher Settings -> Theme)
    SelectThemePreset(crate::ha_launcher::client::ui_theme::ThemePreset),
    SetThemeAppearance(crate::ha_launcher::client::ui_theme::ThemeAppearance),
    SetThemeBackgroundMode(crate::ha_launcher::client::ui_theme::BackgroundMode),
    SetGradientDirection(crate::ha_launcher::client::ui_theme::GradientDirection),
    ToggleGradientThreeStops,
    StepGradientMidPos(i8),
    SelectAccentSwatch(u32),
    SelectBgSwatch(u32),
    SelectGradStartSwatch(u32),
    SelectGradEndSwatch(u32),
    ResetTheme,
    // Intro & Installed / File Manager actions
    SkipIntro,
    SetInstalledSubTab(crate::ha_launcher::catalog::InstalledSubTab),
    SetInstalledFilter(crate::ha_launcher::catalog::InstalledFilter),
    CycleInstalledSort,
    ExportLocal(usize),
    FmNavigateRoot(&'static str),
    FmBreadcrumb(usize),
    FmBack,
    FmForward,
    FmUp,
    FmOpenEntry(usize),
    FmToggleSelect(usize),
    FmSelectAll,
    FmClearSelection,
    FmCopy,
    FmCut,
    FmPaste,
    FmImportHere,
    FmOpenNewFolder,
    FmSubmitNewFolder,
    FmOpenRename(usize),
    FmOpenRenameSelected,
    FmSubmitRename,
    FmRequestDeleteSingle(usize),
    FmRequestDeleteSelected,
    FmConfirmDelete,
    FmOpenDetails(usize),
    FmExportSingle(usize),
    FmExportSelected,
    FmCloseModal,
}

pub(super) fn button(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    rect: [f32; 4],
    label: &str,
    action: Action,
    accent: bool,
) {
    let radius = (rect[3] * 0.42).clamp(10.0, 22.0);
    button_rounded(ui, targets, rect, label, action, accent, radius);
}

/// As [`button`], with corners of `radius` (Starling's choosers: squarer than the pills).
pub(super) fn button_rounded(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    rect: [f32; 4],
    label: &str,
    action: Action,
    accent: bool,
    radius: f32,
) {
    let [x, y, w, h] = rect;
    ui.rounded(
        x,
        y,
        w,
        h,
        radius,
        if accent {
            my3_accent()
        } else {
            my3_surface_high()
        },
    );
    let padding = (w * 0.10).clamp(8.0, 14.0);
    let font = if w < 90.0 {
        13.0
    } else if h <= 36.0 {
        14.0
    } else {
        15.0
    };
    // A label ending in " v" opens a list (Horizon Android's convention): the "v" is drawn as a
    // chevron at the right, not as a letter after the text.
    let dropdown = label.strip_suffix(" v");
    let label = dropdown.unwrap_or(label);
    let chevron = if dropdown.is_some() { 12.0 + 6.0 } else { 0.0 };
    let fitted = ui.fit_text(
        Face::Medium,
        font,
        label,
        (w - 2.0 * padding - chevron).max(16.0),
    );
    let text_w = ui.measure(Face::Medium, font, &fitted);
    if dropdown.is_some() {
        ui.icon(
            Icon::ChevronDown,
            x + w - padding - 12.0,
            y + (h - 12.0) * 0.5,
            12.0,
            if accent { my3_on_accent() } else { my3_muted() },
        );
    }
    let left_align = matches!(action, Action::Field(_)) || dropdown.is_some();
    let tx = if left_align {
        x + padding
    } else {
        x + ((w - text_w) * 0.5).max(padding)
    };
    let ty = y + ((h - font * 1.45) * 0.5).max(2.0);
    ui.text(
        Face::Medium,
        font,
        tx,
        ty,
        if accent { my3_on_accent() } else { my3_text() },
        &fitted,
    );
    if let Some(c) = ui.clip_rect(rect) {
        targets.push((c, action));
    }
}

/// An icon-only round button (Zalith's tonal circles: no label, no pill).
fn icon_button(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    rect: [f32; 4],
    icon: Icon,
    action: Action,
    background: u32,
    foreground: u32,
) {
    let [x, y, w, h] = rect;
    ui.rounded(x, y, w, h, h * 0.5, background);
    let size = (h * 0.55).clamp(14.0, 22.0);
    ui.icon(
        icon,
        x + (w - size) * 0.5,
        y + (h - size) * 0.5,
        size,
        foreground,
    );
    if let Some(c) = ui.clip_rect(rect) {
        targets.push((c, action));
    }
}

fn toggle(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    rect: [f32; 4],
    on: bool,
    action: Action,
) {
    let [x, y, w, h] = rect;
    ui.text(
        Face::Medium,
        13.5,
        x,
        y + (h - 20.0) * 0.5,
        if on { my3_accent() } else { my3_muted() },
        if on { "Enabled" } else { "Off" },
    );
    let track_x = x + w - 52.0;
    let track_y = y + (h - 26.0) * 0.5;
    ui.rounded(
        track_x,
        track_y,
        50.0,
        26.0,
        13.0,
        if on { my3_accent() } else { my3_surface_high() },
    );
    ui.rounded(
        track_x + if on { 26.0 } else { 4.0 },
        track_y + 3.0,
        20.0,
        20.0,
        10.0,
        if on { my3_on_accent() } else { my3_muted() },
    );
    if let Some(c) = ui.clip_rect([x, y, w, h]) {
        targets.push((c, action));
    }
}

/// Settings list metrics: one tonal container per group, 64dp rows with 12dp gaps.
const SETTINGS_ROW_H: f32 = 64.0;
const SETTINGS_ROW_GAP: f32 = 12.0;
const SETTINGS_GROUP_PAD: f32 = 8.0;
const SETTINGS_GROUP_LABEL_H: f32 = 34.0;
const SETTINGS_GROUP_GAP: f32 = 12.0;

fn settings_group_height(rows: usize) -> f32 {
    SETTINGS_GROUP_PAD * 2.0
        + rows as f32 * SETTINGS_ROW_H
        + rows.saturating_sub(1) as f32 * SETTINGS_ROW_GAP
}

/// The one group-title style: a small muted sentence-case label above its card.
fn settings_group_label(ui: &mut Ui, x: f32, y: f32, title: &str) {
    ui.text(Face::SemiBold, 12.5, x + 4.0, y + 2.0, my3_muted(), title);
}

/// One laid-out piece of the settings list, in content coordinates.
enum SettingsSlot<'a> {
    Label(&'a str),
    Group(&'a [(&'a str, &'a str, SettingControl<'a>)]),
}

/// Walks the rows in order, reporting each group title and row group at its offset from the
/// top, and returns the total content height. Every category lays out through this.
fn settings_walk<'a>(
    rows: &'a [(&'a str, &'a str, SettingControl<'a>)],
    mut visit: impl FnMut(f32, f32, SettingsSlot<'a>),
) -> f32 {
    let mut y = 0.0;
    let mut i = 0;
    while i < rows.len() {
        if let SettingControl::SectionHeader(title, _) = &rows[i].2 {
            visit(y, SETTINGS_GROUP_LABEL_H, SettingsSlot::Label(title));
            y += SETTINGS_GROUP_LABEL_H;
            i += 1;
            let start = i;
            while i < rows.len() && !matches!(&rows[i].2, SettingControl::SectionHeader(..)) {
                i += 1;
            }
            if i > start {
                let height = settings_group_height(i - start);
                visit(y, height, SettingsSlot::Group(&rows[start..i]));
                y += height + SETTINGS_GROUP_GAP;
            }
        } else {
            visit(
                y,
                SETTINGS_ROW_H,
                SettingsSlot::Group(std::slice::from_ref(&rows[i])),
            );
            y += SETTINGS_ROW_H + SETTINGS_GROUP_GAP;
            i += 1;
        }
    }
    y
}

fn settings_rows_height(rows: &[(&str, &str, SettingControl<'_>)]) -> f32 {
    settings_walk(rows, |_, _, _| {})
}

/// The offset of row `index` from the top of the content, for keeping a focused field
/// above the keyboard.
fn settings_row_top(rows: &[(&str, &str, SettingControl<'_>)], index: usize) -> f32 {
    let mut seen = 0;
    let mut top = 0.0;
    settings_walk(rows, |y, _, slot| {
        if let SettingsSlot::Group(group) = slot {
            if index >= seen && index < seen + group.len() {
                top = y
                    + SETTINGS_GROUP_PAD
                    + (index - seen) as f32 * (SETTINGS_ROW_H + SETTINGS_ROW_GAP);
            }
            seen += group.len();
        }
    });
    top
}

/// Draws the whole settings list of a category: muted group labels and tonal cards of rows.
#[allow(clippy::too_many_arguments)]
fn draw_settings_rows(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    list_targets: &mut Vec<([f32; 4], Action)>,
    x: f32,
    w: f32,
    top: f32,
    bottom: f32,
    y0: f32,
    scroll: f32,
    rows: &[(&str, &str, SettingControl<'_>)],
) {
    settings_walk(rows, |y, height, slot| {
        let y = y0 + y - scroll;
        match slot {
            SettingsSlot::Label(title) => {
                if y + 20.0 >= top && y <= bottom {
                    settings_group_label(ui, x, y, title);
                }
            }
            SettingsSlot::Group(group) => {
                if y + height < top || y > bottom {
                    return;
                }
                ui.rounded(x, y, w, height, 20.0, my3_surface());
                let mut row_y = y + SETTINGS_GROUP_PAD;
                for &(title, subtitle, control) in group {
                    if row_y + SETTINGS_ROW_H >= top && row_y <= bottom {
                        draw_setting_row(
                            ui,
                            targets,
                            list_targets,
                            x + SETTINGS_GROUP_PAD,
                            row_y,
                            w - SETTINGS_GROUP_PAD * 2.0,
                            SETTINGS_ROW_H,
                            title,
                            subtitle,
                            control,
                        );
                    }
                    row_y += SETTINGS_ROW_H + SETTINGS_ROW_GAP;
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_setting_row(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    list_targets: &mut Vec<([f32; 4], Action)>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    subtitle: &str,
    right_control: SettingControl<'_>,
) {
    if matches!(right_control, SettingControl::SectionHeader(..)) {
        return;
    }
    ui.rounded(x, y, w, h, 16.0, my3_card_bg());

    let reserved = match right_control {
        SettingControl::Toggle(..) => 136.0,
        SettingControl::Button(..) => 204.0,
        SettingControl::TextField { .. } => 214.0,
        SettingControl::Stepper(..) => 190.0,
        SettingControl::Slider { .. } => 220.0,
        SettingControl::SectionHeader(..) => 0.0,
    };
    let text_max = (w - reserved).max(60.0);
    let fitted_title = ui.fit_text(Face::SemiBold, 15.0, title, text_max);
    ui.text(
        Face::SemiBold,
        15.0,
        x + 16.0,
        y + 13.0,
        my3_text(),
        &fitted_title,
    );
    let fitted_sub = ui.fit_text(Face::Regular, 12.5, subtitle, text_max);
    ui.text(
        Face::Regular,
        12.5,
        x + 16.0,
        y + 35.0,
        my3_muted(),
        &fitted_sub,
    );

    match right_control {
        SettingControl::SectionHeader(..) => {}
        SettingControl::Toggle(on, action) => {
            let rect = [x + w - 122.0, y + (h - 38.0) * 0.5, 108.0, 38.0];
            list_targets.push((rect, action));
            toggle(ui, targets, rect, on, action);
        }
        SettingControl::Button(label, action, _accent) => {
            let bw = 176.0f32.min(w * 0.44);
            let rect = [x + w - bw - 14.0, y + (h - 38.0) * 0.5, bw, 38.0];
            list_targets.push((rect, action));
            ui.rounded(rect[0], rect[1], rect[2], rect[3], 19.0, my3_surface_high());
            let fitted = ui.fit_text(Face::Medium, 13.5, label, rect[2] - 20.0);
            ui.centered_fit(Face::Medium, 13.5, rect, my3_text(), &fitted);
            // The hit target: the tonal pill is drawn here, so it must be tappable here too.
            if let Some(c) = ui.clip_rect(rect) {
                targets.push((c, action));
            }
        }
        SettingControl::TextField {
            label,
            value,
            hint,
            active,
            action,
        } => {
            let bw = 186.0f32.min(w * 0.46);
            let fh = if label.is_empty() { 36.0 } else { 42.0 };
            let rect = ui.text_field(
                x + w - bw - 14.0,
                y + (h - fh) * 0.5,
                bw,
                fh,
                label,
                value,
                hint,
                active,
            );
            list_targets.push((rect, action));
            if let Some(c) = ui.clip_rect(rect) {
                targets.push((c, action));
            }
        }
        SettingControl::Stepper(value_label, minus_action, plus_action) => {
            let right_x = x + w - 14.0;
            let plus_rect = [right_x - 36.0, y + (h - 36.0) * 0.5, 36.0, 36.0];
            let val_w = 88.0;
            let val_x = plus_rect[0] - val_w - 6.0;
            let minus_rect = [val_x - 36.0 - 6.0, y + (h - 36.0) * 0.5, 36.0, 36.0];

            ui.rounded(
                val_x,
                y + (h - 36.0) * 0.5,
                val_w,
                36.0,
                12.0,
                my3_surface_high(),
            );
            let fitted_v = ui.fit_text(Face::SemiBold, 13.5, value_label, val_w - 10.0);
            let tw = ui.measure(Face::SemiBold, 13.5, &fitted_v);
            ui.text(
                Face::SemiBold,
                13.5,
                val_x + (val_w - tw) * 0.5,
                y + (h - 20.0) * 0.5,
                my3_text(),
                &fitted_v,
            );
            list_targets.push((minus_rect, minus_action));
            list_targets.push((plus_rect, plus_action));
            button(ui, targets, minus_rect, "-", minus_action, false);
            button(ui, targets, plus_rect, "+", plus_action, false);
        }
        SettingControl::Slider {
            value_label,
            fraction,
            minus_action,
            plus_action,
        } => {
            let right_x = x + w - 14.0;
            let plus_rect = [right_x - 34.0, y + (h - 34.0) * 0.5, 34.0, 34.0];
            let track_w = 112.0f32.min((w * 0.26).max(76.0));
            let track_x = plus_rect[0] - track_w - 6.0;
            let minus_rect = [track_x - 34.0 - 6.0, y + (h - 34.0) * 0.5, 34.0, 34.0];

            let pill_y = y + (h - 36.0) * 0.5;
            ui.rounded(track_x, pill_y, track_w, 36.0, 12.0, my3_surface_high());

            // M3 Expressive value label over a thin linear track with an active thumb.
            let fitted_v = ui.fit_text(Face::SemiBold, 12.0, value_label, track_w - 12.0);
            let tw = ui.measure(Face::SemiBold, 12.0, &fitted_v);
            ui.text(
                Face::SemiBold,
                12.0,
                track_x + (track_w - tw) * 0.5,
                pill_y + 4.0,
                my3_text(),
                &fitted_v,
            );

            let bar_x = track_x + 10.0;
            let bar_w = (track_w - 20.0).max(24.0);
            let bar_y = pill_y + 24.0;
            let t = fraction.clamp(0.0, 1.0);
            ui.rounded(bar_x, bar_y, bar_w, 6.0, 3.0, my3_surface_high());
            let fill_w = (bar_w * t).max(6.0);
            ui.rounded(bar_x, bar_y, fill_w, 6.0, 3.0, my3_accent());
            let thumb_x = (bar_x + bar_w * t - 2.0).clamp(bar_x, bar_x + bar_w - 4.0);
            ui.rounded(thumb_x, bar_y - 2.0, 4.0, 10.0, 2.0, my3_text());

            let left_half = [track_x, pill_y, track_w * 0.5, 36.0];
            let right_half = [track_x + track_w * 0.5, pill_y, track_w * 0.5, 36.0];
            if let Some(c) = ui.clip_rect([track_x, pill_y, track_w, 36.0]) {
                SLIDER_TRACK_TARGETS.with(|t| t.borrow_mut().push((c, minus_action, bar_x, bar_w)));
            }
            if let Some(c) = ui.clip_rect(left_half) {
                targets.push((c, minus_action));
            }
            if let Some(c) = ui.clip_rect(right_half) {
                targets.push((c, plus_action));
            }
            list_targets.push((left_half, minus_action));
            list_targets.push((right_half, plus_action));
            list_targets.push((minus_rect, minus_action));
            list_targets.push((plus_rect, plus_action));
            button(ui, targets, minus_rect, "-", minus_action, false);
            button(ui, targets, plus_rect, "+", plus_action, false);
        }
    }
}

#[derive(Clone, Copy)]
enum SettingControl<'a> {
    SectionHeader(&'a str, Icon),
    Toggle(bool, Action),
    Button(&'a str, Action, bool),
    TextField {
        label: &'a str,
        value: &'a str,
        hint: &'a str,
        active: bool,
        action: Action,
    },
    Stepper(&'a str, Action, Action),
    Slider {
        value_label: &'a str,
        fraction: f32,
        minus_action: Action,
        plus_action: Action,
    },
}

fn page_icon(page: Page) -> Icon {
    match page {
        Page::Play => Icon::Play,
        Page::Mods => Icon::Mods,
        Page::Packs => Icon::Packs,
        Page::Shaders => Icon::Shaders,
        Page::Installed => Icon::Installed,
        Page::Settings => Icon::Settings,
        Page::Accounts => Icon::Person,
    }
}

fn icon_action_button(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    rect: [f32; 4],
    bg: u32,
    icon: Icon,
    action: Action,
) {
    let [x, y, w, h] = rect;
    ui.rounded(x, y, w, h, 15.0, bg);
    let icon_size = 18.0;
    ui.icon(
        icon,
        x + (w - icon_size) * 0.5,
        y + (h - icon_size) * 0.5,
        icon_size,
        my3_text(),
    );
    targets.push((rect, action));
}

#[allow(clippy::too_many_arguments)]
fn draw_my3_progress_view(
    ui: &mut Ui,
    targets: &mut Vec<([f32; 4], Action)>,
    content_x: f32,
    content_w: f32,
    h: f32,
    title: &str,
    subtitle_left: &str,
    subtitle_right: &str,
    speed_label: &str,
    eta_label: &str,
    step_index: usize,
    steps: &[&str],
    fraction: f32,
    shimmer_phase: f32,
    stage_text: &str,
    paused: bool,
    pause_action: Action,
    cancel_action: Action,
) {
    let center_y = (h * 0.44).clamp(168.0, h - 135.0);
    let title_fitted = ui.fit_text(Face::SemiBold, 23.0, title, content_w);
    ui.text(
        Face::SemiBold,
        23.0,
        content_x,
        center_y - 68.0,
        my3_text(),
        &title_fitted,
    );

    // Step indicator pill badge next to subtitle
    let step_badge = format!(
        "Step {} of {}",
        (step_index + 1).min(steps.len()),
        steps.len().max(1)
    );
    let badge_w = (ui.measure(Face::SemiBold, 12.0, &step_badge) + 18.0).max(76.0);
    ui.rounded(
        content_x,
        center_y - 34.0,
        badge_w,
        22.0,
        11.0,
        my3_accent_soft(),
    );
    ui.text(
        Face::SemiBold,
        12.0,
        content_x + 9.0,
        center_y - 31.0,
        my3_accent(),
        &step_badge,
    );

    let right_w = ui.measure(Face::Medium, 13.5, subtitle_right);
    let left_x = content_x + badge_w + 10.0;
    let left_max = (content_w - badge_w - right_w - 24.0).max(60.0);
    let left_fitted = ui.fit_text(Face::Regular, 13.5, subtitle_left, left_max);
    ui.text(
        Face::Regular,
        13.5,
        left_x,
        center_y - 32.0,
        my3_muted(),
        &left_fitted,
    );
    ui.text(
        Face::Medium,
        13.5,
        content_x + content_w - right_w,
        center_y - 32.0,
        my3_text(),
        subtitle_right,
    );

    // Thick Material You 3 rounded progress bar (#9A7BFF on #2B2937) with animated shimmer.
    let bar_y = center_y + 2.0;
    let bar_h = 12.0;
    ui.rounded(content_x, bar_y, content_w, bar_h, 6.0, my3_track());
    let clamped = fraction.clamp(0.0, 1.0);
    if clamped > 0.0 {
        let fill_w = (content_w * clamped).max(bar_h).min(content_w);
        ui.rounded(content_x, bar_y, fill_w, bar_h, 6.0, my3_accent());
        if !paused && fill_w > 36.0 {
            let sw = (fill_w * 0.25).clamp(24.0, 72.0);
            let sx = content_x + (fill_w - sw) * shimmer_phase.clamp(0.0, 1.0);
            ui.rounded(
                sx,
                bar_y + 2.0,
                sw,
                bar_h - 4.0,
                4.0,
                color::hex(0xC9B8FF, 165),
            );
        }
    }

    // Stage description on left + Download Speed & ETA on right
    let metrics_line = format!("{speed_label}  •  {eta_label}");
    let metrics_w = ui.measure(Face::Medium, 13.0, &metrics_line);
    let stage_line = if paused {
        format!("Paused • {stage_text}")
    } else {
        stage_text.to_owned()
    };
    let stage_max = (content_w - metrics_w - 16.0).max(80.0);
    let stage_fitted = ui.fit_text(Face::Regular, 13.0, &stage_line, stage_max);
    ui.text(
        Face::Regular,
        13.0,
        content_x,
        bar_y + 20.0,
        my3_muted(),
        &stage_fitted,
    );
    ui.text(
        Face::Medium,
        13.0,
        content_x + content_w - metrics_w,
        bar_y + 20.0,
        my3_accent(),
        &metrics_line,
    );

    // Multi-step visual progress pills row
    if !steps.is_empty() {
        let step_y = bar_y + 48.0;
        let gap = 6.0;
        let n = steps.len() as f32;
        let pill_w = ((content_w - gap * (n - 1.0)) / n).max(36.0);
        for (idx, name) in steps.iter().enumerate() {
            let px = content_x + idx as f32 * (pill_w + gap);
            let done = idx < step_index;
            let active = idx == step_index;
            let bg = if active {
                my3_accent_soft()
            } else if done {
                my3_surface_high()
            } else {
                my3_surface()
            };
            let border_col = if active || done {
                my3_accent()
            } else {
                my3_border()
            };
            ui.rounded(px, step_y, pill_w, 26.0, 8.0, bg);
            ui.border(px, step_y, pill_w, 26.0, 8.0, border_col);
            let prefix = if done { "✓ " } else { "" };
            let step_txt = format!("{prefix}{name}");
            let fitted = ui.fit_text(Face::Medium, 11.5, &step_txt, pill_w - 10.0);
            let tw = ui.measure(Face::Medium, 11.5, &fitted);
            ui.text(
                Face::Medium,
                11.5,
                px + (pill_w - tw) * 0.5,
                step_y + 5.0,
                if active || done {
                    my3_text()
                } else {
                    my3_muted()
                },
                &fitted,
            );
        }
    }

    // Bottom-right MY3 Pause (||) and Cancel (X) rounded square buttons.
    let btn_y = (h - 62.0).max(bar_y + 82.0);
    let cancel_x = content_x + content_w - 46.0;
    let pause_x = cancel_x - 56.0;
    icon_action_button(
        ui,
        targets,
        [pause_x, btn_y, 46.0, 46.0],
        my3_pause_bg(),
        if paused { Icon::Play } else { Icon::Pause },
        pause_action,
    );
    icon_action_button(
        ui,
        targets,
        [cancel_x, btn_y, 46.0, 46.0],
        my3_cancel_bg(),
        Icon::Close,
        cancel_action,
    );
}

impl Launcher {
    /// The same spatial focus algorithm as the game's controller menus.
    pub(super) fn navigate(&mut self, key: &KeyEvent) -> bool {
        self.navigate_key(&key.logical_key)
    }
    pub(super) fn navigate_key(&mut self, key: &winit::keyboard::Key) -> bool {
        use crate::ha_launcher::client::gamepad::{self, Button};
        use winit::keyboard::{Key, NamedKey};
        if self.pending_focus.is_some() {
            return true;
        }
        if self.catalog.editing.is_some() || self.targets.is_empty() {
            return false;
        }
        let button = match key {
            Key::Named(NamedKey::ArrowUp) => Button::DPadUp,
            Key::Named(NamedKey::ArrowDown) => Button::DPadDown,
            Key::Named(NamedKey::ArrowLeft) => Button::DPadLeft,
            Key::Named(NamedKey::ArrowRight) => Button::DPadRight,
            Key::Named(NamedKey::Tab) => {
                self.focus = Some(self.focus.map_or(0, |i| (i + 1) % self.targets.len()));
                return true;
            }
            _ => return false,
        };
        if matches!(button, Button::DPadUp | Button::DPadDown)
            && let Some((_, action)) = self.focus.and_then(|i| self.targets.get(i))
            && let Some(index) = self.list_targets.iter().position(|(_, a)| a == action)
        {
            let rects: Vec<_> = self.list_targets.iter().map(|(r, _)| *r).collect();
            if let Some(next) = gamepad::focus_step_strict(rects[index], button, &rects)
                && let Some(view) = self.list_view
            {
                let (rect, action) = self.list_targets[next];
                let scroll = if let Some(chooser) = &mut self.chooser {
                    &mut chooser.scroll
                } else if let Some(modal) = &mut self.catalog.project_modal {
                    &mut modal.scroll
                } else {
                    &mut self.catalog.scroll
                };
                *scroll = super::gesture::reveal(*scroll, rect, view);
                self.pending_focus = Some(action);
                self.focus = None;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                return true;
            }
        }
        self.focus = Some(
            if let Some(index) = self.focus.filter(|i| *i < self.targets.len()) {
                let rects: Vec<_> = self.targets.iter().map(|(rect, _)| *rect).collect();
                gamepad::focus_step_rect(rects[index], button, &rects).unwrap_or(index)
            } else {
                0
            },
        );
        true
    }

    pub(super) fn draw_pages(&mut self) -> Result<()> {
        // Page drawing borrows `self` mutably (settings and the project modal do), so lend the
        // renderer and its resources out as plain locals while the frame is built, and put them
        // back whatever the result is.
        let Some(mut r) = self.renderer.take() else {
            return Ok(());
        };
        let Some(gui) = self.gui.take() else {
            self.renderer = Some(r);
            return Ok(());
        };
        let result = self.draw_pages_with(&mut r, &gui);
        self.renderer = Some(r);
        self.gui = Some(gui);
        result
    }

    /// Draws one launcher frame with the renderer lent out (see `draw_pages`).
    fn draw_pages_with(&mut self, r: &mut Renderer, gui: &game::UiResources) -> Result<()> {
        if r.suspended {
            return Ok(());
        }
        self.targets.clear();
        SLIDER_TRACK_TARGETS.with(|t| t.borrow_mut().clear());
        self.list_targets.clear();
        self.list_view = None;

        // Fullscreen MCPE + GoyControl Editor with Draggable Floating Menu Pod
        if let Some(tc) = &mut self.control_editor {
            let game_home = self.catalog.config.game_home(&self.home);
            let prev_cwd = std::env::current_dir().ok();
            let _ = std::env::set_current_dir(&game_home);
            let mut b = HudBatch::scratch([r.config.width, r.config.height]);
            tc.viewport(r.config.width, r.config.height);
            let profile_name = tc.settings.active_profile.clone();
            crate::ha_launcher::client::touch_ui::draw_hud_editor(
                tc,
                &mut b,
                &gui.atlas,
                &profile_name,
                None,
            );
            if let Some(prev) = prev_cwd {
                let _ = std::env::set_current_dir(prev);
            }
            if !r.render(&game::loading_frame(&b))? && !b.patches.is_empty() {
                crate::ha_launcher::client::ui_theme::reset_atlas();
            }
            return Ok(());
        }

        let mut b = HudBatch::scratch([r.config.width, r.config.height]);
        let mut ui = Ui::mobile(&gui.atlas, &mut b, (0.0, 0.0));
        // Keep ui.w and ui.h synchronized with Launcher::ui_density(). When the soft keyboard is
        // active, compute ime_top_dp and bias scroll offsets / modal Y positions instead of shrinking ui.h.
        let ime_top_dp = if self.catalog.editing.is_some() {
            crate::ha_launcher::native_ime::viewport_bottom()
                .map(|bottom_px| (bottom_px as f32 / ui.density).clamp(110.0, ui.h))
        } else {
            None
        };
        let (w, h) = (ui.w, ui.h);
        let active_th = crate::ha_launcher::client::ui_theme::active_theme();
        // The background bleeds to the edges; everything interactive stays inside the safe area.
        ui.draw_theme_background(0.0, 0.0, w, h, &active_th);
        ui.avoid_cutout(safe_insets_px());
        let (w, h) = (ui.w, ui.h);

        // ---- Top bar (Zalith-style: title and back/home left, filled icon buttons right;
        // the selected button expands into a labelled pill) ----
        let page_now = self.catalog.page;
        let bar_y = 6.0;
        let bar_h = 40.0;
        if page_now == Page::Play {
            ui.text(Face::SemiBold, 17.0, 16.0, bar_y + 10.0, my3_text(), "Starling");
        } else {
            ui.icon(Icon::ArrowLeft, 14.0, bar_y + 9.0, 22.0, my3_text());
            self.targets
                .push(([8.0, bar_y, 36.0, bar_h], Action::Page(Page::Play)));
            ui.icon(Icon::Home, 52.0, bar_y + 9.0, 22.0, my3_text());
            self.targets
                .push(([48.0, bar_y, 36.0, bar_h], Action::Page(Page::Play)));
            let title = match page_now {
                Page::Mods | Page::Packs | Page::Shaders => "Download",
                Page::Installed => "Library",
                Page::Settings => "Settings",
                Page::Accounts => "Accounts",
                Page::Play => "Starling",
            };
            let fitted_title = ui.fit_text(Face::SemiBold, 17.0, title, (w * 0.4).max(80.0));
            ui.text(Face::SemiBold, 17.0, 96.0, bar_y + 10.0, my3_text(), &fitted_title);
        }
        let mut end_x = w - 12.0;
        let top_buttons: [(Icon, &str, Page, bool); 2] = [
            (
                Icon::Download,
                "Download",
                Page::Mods,
                matches!(page_now, Page::Mods | Page::Packs | Page::Shaders),
            ),
            (
                Icon::GearWheel,
                "Settings",
                Page::Settings,
                page_now == Page::Settings,
            ),
        ];
        for (icon, label, target, selected) in top_buttons.iter().rev() {
            let tw = if *selected {
                ui.measure(Face::Medium, 13.5, label) + 12.0 + 8.0 + 22.0 + 12.0
            } else {
                40.0
            };
            let bx = end_x - tw;
            if *selected {
                ui.rounded(bx, bar_y, tw, bar_h, bar_h * 0.5, my3_nav_active());
            }
            let ix = if *selected {
                bx + 12.0
            } else {
                bx + (tw - 22.0) * 0.5
            };
            ui.icon(*icon, ix, bar_y + (bar_h - 22.0) * 0.5, 22.0, my3_text());
            if *selected {
                ui.text(
                    Face::Medium,
                    13.5,
                    ix + 30.0,
                    bar_y + (bar_h - 19.0) * 0.5,
                    my3_text(),
                    label,
                );
            }
            self.targets
                .push(([bx, bar_y, tw, bar_h], Action::Page(*target)));
            end_x = bx - 8.0;
        }
        // The folder button never takes a pill (Zalith's file-manager button).
        let fx = end_x - 40.0;
        ui.icon(
            Icon::Installed,
            fx + 9.0,
            bar_y + (bar_h - 22.0) * 0.5,
            22.0,
            my3_text(),
        );
        let folder = if page_now == Page::Installed {
            Action::SetInstalledSubTab(
                if self.catalog.installed_sub_tab
                    == crate::ha_launcher::catalog::InstalledSubTab::FileManager
                {
                    crate::ha_launcher::catalog::InstalledSubTab::Library
                } else {
                    crate::ha_launcher::catalog::InstalledSubTab::FileManager
                },
            )
        } else {
            Action::Page(Page::Installed)
        };
        self.targets.push(([fx, bar_y, 40.0, bar_h], folder));

        let has_any_modal = self.catalog.project_modal.is_some()
            || self.catalog.fm_modal.is_some()
            || self.chooser.is_some()
            || self.login.visible
            || self.setup_destination_open
            || self.exit_confirmation;
        self.anim.step(
            self.catalog.page,
            self.catalog.settings_category,
            62.0,
            has_any_modal,
            self.catalog.sections,
        );

        // ---- Left rail on the catalog and settings screens (Zalith's sub-screen rail:
        // icon in a tonal pill when selected, short label under it) ----
        let rail_items: Vec<(Icon, &str, Action, bool)> = match page_now {
            Page::Mods | Page::Packs | Page::Shaders => vec![
                (Icon::Mods, "Mods", Action::Page(Page::Mods), page_now == Page::Mods),
                (Icon::Packs, "Packs", Action::Page(Page::Packs), page_now == Page::Packs),
                (
                    Icon::Shaders,
                    "Shaders",
                    Action::Page(Page::Shaders),
                    page_now == Page::Shaders,
                ),
            ],
            Page::Settings => {
                let cat = self.catalog.settings_category;
                vec![
                    (
                        Icon::Monitor,
                        "Video",
                        Action::SettingsCat(SettingsCategory::Video),
                        cat == SettingsCategory::Video,
                    ),
                    (
                        Icon::Gamepad,
                        "Controls",
                        Action::SettingsCat(SettingsCategory::Controls),
                        cat == SettingsCategory::Controls,
                    ),
                    (
                        Icon::Gear,
                        "Launcher",
                        Action::SettingsCat(SettingsCategory::Launcher),
                        cat == SettingsCategory::Launcher,
                    ),
                    (
                        Icon::Flask,
                        "Lab",
                        Action::SettingsCat(SettingsCategory::Experimental),
                        cat == SettingsCategory::Experimental,
                    ),
                    (
                        Icon::Terminal,
                        "Logs",
                        Action::SettingsCat(SettingsCategory::Diagnostics),
                        cat == SettingsCategory::Diagnostics,
                    ),
                ]
            }
            _ => Vec::new(),
        };
        let rail_w = if rail_items.is_empty() { 0.0 } else { 80.0 };
        if !rail_items.is_empty() {
            let item_h = (((h - 84.0) / rail_items.len() as f32)).clamp(52.0, 64.0);
            let mut ry = 64.0;
            for (icon, label, action, selected) in &rail_items {
                if *selected {
                    ui.rounded(12.0, ry + 4.0, rail_w - 16.0, 32.0, 16.0, my3_nav_active());
                }
                ui.icon(
                    *icon,
                    12.0 + (rail_w - 16.0 - 22.0) * 0.5,
                    ry + 9.0,
                    22.0,
                    my3_text(),
                );
                let tw = ui.measure(Face::Medium, 10.5, label);
                ui.text(
                    Face::Medium,
                    10.5,
                    12.0 + (rail_w - 16.0 - tw) * 0.5,
                    ry + 40.0,
                    if *selected { my3_text() } else { my3_muted() },
                    label,
                );
                self.targets.push(([4.0, ry, rail_w, item_h], *action));
                ry += item_h;
            }
        }

        // ---- Main content (full width below the bar, beside the rail when there is one) ----
        let content_x = 16.0 + rail_w + if rail_w > 0.0 { 8.0 } else { 0.0 };
        let content_w = (w - content_x - 16.0).max(160.0);
        let compact = content_w < 430.0;
        let page = self.catalog.page;
        let slide_y = self.anim.page_slide;

        // When any catalog item (Mod, Pack, Shader) is downloading/installing, take the entire
        // middle screen to show the MY3 downloading view with Speed, ETA, and Steps.
        if let Some((source_id, _)) = self
            .catalog
            .downloading
            .as_ref()
            .filter(|_| self.catalog.busy())
        {
            let frac = self.catalog.progress_fraction().clamp(0.0, 1.0);
            self.anim.progress_smooth = frac;
            let smooth_frac = self.anim.progress_smooth.clamp(0.04, 1.0);
            let total_mib = f64::from(self.catalog.downloading_size_mib.max(1.0));
            let done_mib = (total_mib * f64::from(frac)).clamp(0.0, total_mib);
            let title = if self.catalog.downloading_title.is_empty() {
                "Downloading add-on...".to_owned()
            } else {
                format!("Installing {}", self.catalog.downloading_title)
            };
            let sub_left = format!(
                "Minecraft 26.3 • {} • Profile {}",
                source_id.label(),
                self.catalog.config.profile + 1
            );
            let sub_right = format!("{done_mib:.1} / {total_mib:.1} MiB ({:.0}%)", frac * 100.0);
            let stage = self.catalog.progress_stage();
            let step_idx = if frac < 0.15 {
                0
            } else if frac < 0.72 {
                1
            } else if frac < 0.92 {
                2
            } else {
                3
            };
            draw_my3_progress_view(
                &mut ui,
                &mut self.targets,
                content_x,
                content_w,
                h,
                &title,
                &sub_left,
                &sub_right,
                &self.catalog.transfer.speed_label(),
                &self.catalog.transfer.eta_label(done_mib, total_mib),
                step_idx,
                &["Resolve", "Download", "Verify", "Install"],
                smooth_frac,
                self.anim.shimmer_phase,
                &stage,
                self.catalog.is_paused(),
                Action::PauseCatalogDownload,
                Action::CancelCatalogDownload,
            );
        } else if page == Page::Play {
            use crate::ha_launcher::client::official_install::InstallStage;
            let installed = crate::ha_launcher::client::official_install::ready(&self.home);
            let installing = self.worker.is_some();
            let progress = *self
                .install
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if installing {
                let current = InstallStage::ALL
                    .iter()
                    .position(|s| *s == progress.stage)
                    .unwrap_or(0);
                let fraction = if progress.total > 0 {
                    progress.done as f32 / progress.total as f32
                } else {
                    0.0
                };
                let overall = ((current as f32 + fraction.clamp(0.0, 1.0)) / 6.0).clamp(0.02, 1.0);
                self.anim.progress_smooth = overall;
                let smooth_overall = self.anim.progress_smooth.clamp(0.02, 1.0);
                let (done_mib, total_mib) =
                    if progress.stage == InstallStage::Download && progress.total > 0 {
                        (
                            progress.done as f64 / 1_048_576.0,
                            progress.total as f64 / 1_048_576.0,
                        )
                    } else {
                        (55.3 * f64::from(overall), 55.3)
                    };
                let paused = self.install_paused.load(Ordering::Relaxed);
                self.install_transfer.observe(done_mib, paused);
                let sub_left = format!(
                    "Minecraft 26.3 • Profile {}",
                    self.catalog.config.profile + 1
                );
                let sub_right = format!(
                    "{done_mib:.1} / {total_mib:.1} MiB ({:.0}%)",
                    overall * 100.0
                );
                let stage_text = match progress.stage {
                    InstallStage::Download => "Downloading Java Edition 26.3 client.jar",
                    other => other.label(),
                };
                draw_my3_progress_view(
                    &mut ui,
                    &mut self.targets,
                    content_x,
                    content_w,
                    h,
                    "Getting your game ready",
                    &sub_left,
                    &sub_right,
                    &self.install_transfer.speed_label(),
                    &self.install_transfer.eta_label(done_mib, total_mib),
                    current,
                    &[
                        "Manifest",
                        "Metadata",
                        "Client JAR",
                        "Verify",
                        "Extract",
                        "Ready",
                    ],
                    smooth_overall,
                    self.anim.shimmer_phase,
                    stage_text,
                    paused,
                    Action::PauseInstall,
                    Action::CancelInstall,
                );
            } else {
                // Zalith-shaped home: the main area is empty background with one version
                // card, and the docked column at bottom-right (skin preview, account card,
                // version card) does the work. No worlds section.
                let top_y = 62.0 + slide_y;
                let bottom = (h - 16.0).max(top_y + 240.0);
                let dock_w = if content_w > 560.0 { 300.0 } else { 0.0 };
                let main_w = if dock_w > 0.0 {
                    content_w - dock_w - 12.0
                } else {
                    content_w
                };
                let account_name = self
                    .login
                    .profile
                    .clone()
                    .unwrap_or_else(|| self.catalog.config.name.clone());
                let has_account = self.login.signed_in || !account_name.trim().is_empty();
                let launching = self.launching;

                // Profile cards (Zalith's version cards): tap selects, the play button
                // selects and launches.
                {
                    let profiles = launcher_profiles(&self.home, self.catalog.config.profile);
                    let cols = if main_w > 430.0 { 2usize } else { 1usize };
                    let card_w = (main_w - (cols - 1) as f32 * 8.0) / cols as f32;
                    let card_h = 76.0;
                    let mut idx = 0usize;
                    for id in &profiles {
                        let cx = content_x + (idx % cols) as f32 * (card_w + 8.0);
                        let cy = top_y + (idx / cols) as f32 * (card_h + 8.0);
                        if cy + card_h > bottom {
                            break;
                        }
                        ui.rounded(cx, cy, card_w, card_h, 16.0, my3_card_bg());
                        ui.rounded(cx + 12.0, cy + 18.0, 40.0, 40.0, 12.0, my3_surface_high());
                        ui.horizon_logo(cx + 20.0, cy + 26.0, 24.0);
                        ui.text(
                            Face::Medium,
                            14.5,
                            cx + 64.0,
                            cy + 16.0,
                            my3_text(),
                            "Minecraft 26.3",
                        );
                        let sub = ui.fit_text(
                            Face::Regular,
                            12.0,
                            &format!(
                                "Profile {} \u{2022} {}",
                                id + 1,
                                self.catalog.config.renderer.label()
                            ),
                            (card_w - 168.0).max(60.0),
                        );
                        ui.text(Face::Regular, 12.0, cx + 64.0, cy + 40.0, my3_muted(), &sub);
                        self.targets
                            .push(([cx, cy, card_w, card_h], Action::ChooseProfile(*id)));
                        let play_r = [cx + card_w - 52.0, cy + 18.0, 40.0, 40.0];
                        ui.rounded(play_r[0], play_r[1], 40.0, 40.0, 20.0, my3_surface_high());
                        ui.icon(Icon::Play, play_r[0] + 11.0, play_r[1] + 10.0, 20.0, my3_text());
                        if !launching {
                            self.targets.push((play_r, Action::SelectAndPlay(*id)));
                        }
                        idx += 1;
                    }
                    // New-profile card at the end of the grid.
                    let cx = content_x + (idx % cols) as f32 * (card_w + 8.0);
                    let cy = top_y + (idx / cols) as f32 * (card_h + 8.0);
                    if cy + card_h <= bottom {
                        ui.rounded(cx, cy, card_w, card_h, 16.0, my3_card_bg());
                        ui.icon(Icon::Plus, cx + 18.0, cy + 26.0, 24.0, my3_accent());
                        ui.text(
                            Face::Medium,
                            14.5,
                            cx + 54.0,
                            cy + 28.0,
                            my3_text(),
                            "New profile",
                        );
                        self.targets
                            .push(([cx, cy, card_w, card_h], Action::Profile));
                    }
                }

                // Docked column: skin preview above, account + version cards at the bottom.
                let dock_x = if dock_w > 0.0 {
                    content_x + main_w + 12.0
                } else {
                    content_x
                };
                let dock_w = if dock_w > 0.0 { dock_w } else { content_w };
                let cards_h = 60.0 + 2.0 + 64.0;
                let dy = bottom - cards_h;
                let preview_top = top_y + 8.0;
                let preview_h = (dy - 12.0 - preview_top).max(0.0);
                if preview_h > 40.0 {
                    self.draw_character_preview(
                        &mut ui,
                        has_account,
                        &account_name,
                        dock_x,
                        preview_top,
                        dock_w,
                        preview_h,
                    );
                }

                ui.rounded(dock_x, dy, dock_w, 60.0, 18.0, my3_surface());
                if has_account {
                    ui.avatar_head_2d(dock_x + 12.0, dy + 11.0, 38.0, &account_name);
                    let fitted_name = ui.fit_text(
                        Face::SemiBold,
                        14.5,
                        &account_name,
                        (dock_w - 68.0).max(60.0),
                    );
                    ui.text(
                        Face::SemiBold,
                        14.5,
                        dock_x + 62.0,
                        dy + 12.0,
                        my3_text(),
                        &fitted_name,
                    );
                    ui.text(
                        Face::Regular,
                        12.0,
                        dock_x + 62.0,
                        dy + 34.0,
                        my3_muted(),
                        if self.login.signed_in {
                            "Microsoft account"
                        } else {
                            "Offline profile"
                        },
                    );
                } else {
                    ui.icon(Icon::Plus, dock_x + 18.0, dy + 18.0, 24.0, my3_text());
                    ui.text(
                        Face::SemiBold,
                        15.0,
                        dock_x + 58.0,
                        dy + 20.0,
                        my3_text(),
                        "Add account",
                    );
                }
                self.targets
                    .push(([dock_x, dy, dock_w, 60.0], Action::Page(Page::Accounts)));
                let dy = dy + 60.0 + 2.0;

                ui.rounded(dock_x, dy, dock_w, 64.0, 18.0, my3_surface());
                if installed {
                    ui.rounded(
                        dock_x + 12.0,
                        dy + 12.0,
                        40.0,
                        40.0,
                        12.0,
                        my3_card_bg(),
                    );
                    ui.horizon_logo(dock_x + 20.0, dy + 20.0, 24.0);
                    ui.text(
                        Face::Medium,
                        14.5,
                        dock_x + 64.0,
                        dy + 13.0,
                        my3_text(),
                        "Minecraft 26.3",
                    );
                    let vsub = ui.fit_text(
                        Face::Regular,
                        12.0,
                        &format!(
                            "Profile {} \u{2022} {}",
                            self.catalog.config.profile + 1,
                            self.catalog.config.renderer.label()
                        ),
                        (dock_w - 120.0).max(60.0),
                    );
                    ui.text(
                        Face::Regular,
                        12.0,
                        dock_x + 64.0,
                        dy + 36.0,
                        my3_muted(),
                        &vsub,
                    );
                    self.targets
                        .push(([dock_x, dy, dock_w, 64.0], Action::Profile));
                    ui.icon(
                        Icon::Play,
                        dock_x + dock_w - 34.0,
                        dy + 22.0,
                        20.0,
                        my3_text(),
                    );
                    if !launching {
                        self.targets
                            .push(([dock_x + dock_w - 48.0, dy + 12.0, 40.0, 40.0], Action::Play));
                    }
                } else {
                    ui.text(
                        Face::Medium,
                        14.5,
                        dock_x + 16.0,
                        dy + 22.0,
                        my3_text(),
                        "No version installed",
                    );
                    ui.icon(
                        Icon::Play,
                        dock_x + dock_w - 30.0,
                        dy + 25.0,
                        14.0,
                        my3_muted(),
                    );
                    if !launching {
                        self.targets
                            .push(([dock_x, dy, dock_w, 64.0], Action::Play));
                    }
                }
            }
        } else if page == Page::Accounts {
            self.draw_accounts_page(&mut ui, content_x, content_w, h, slide_y);
        } else if page.is_catalog() {
            let header_y = 62.0 + slide_y;
            ui.text(
                Face::SemiBold,
                19.0,
                content_x,
                header_y,
                my3_text(),
                if page == Page::Mods {
                    "Mods"
                } else if page == Page::Shaders {
                    "Shader Packs"
                } else {
                    "Resource Packs"
                },
            );
            if matches!(page, Page::Shaders | Page::Mods) {
                use crate::ha_launcher::shader_catalog::Origin;
                let seg_w = 100.0;
                for (i, origin) in [Origin::Horizon, Origin::Modrinth].into_iter().enumerate() {
                    let rx = content_x + content_w - (2 - i) as f32 * (seg_w + 6.0) + 6.0;
                    let rect = [rx, header_y - 2.0, seg_w, 30.0];
                    let active = (if page == Page::Mods {
                        self.catalog.config.mod_source
                    } else {
                        self.catalog.config.shader_source
                    }) == origin;
                    button(
                        &mut ui,
                        &mut self.targets,
                        rect,
                        origin.source().label(),
                        if page == Page::Mods {
                            Action::ModSource(origin)
                        } else {
                            Action::ShaderSource(origin)
                        },
                        active,
                    );
                }
            }

            // Search bar + Search button + Open folder / Import file pills
            let search_y = 98.0 + slide_y;
            let search_btn_w = 98.0;
            let field_w = (content_w - search_btn_w - 8.0).max(120.0);
            let search_hint = if page == Page::Mods {
                "Search mods or paste .hmod HTTPS link..."
            } else {
                "Search catalog..."
            };
            let search_rect = ui.text_field(
                content_x,
                search_y,
                field_w,
                36.0,
                "",
                &self.catalog.query,
                search_hint,
                self.catalog.editing == Some("search"),
            );
            self.targets.push((search_rect, Action::Field("search")));

            button(
                &mut ui,
                &mut self.targets,
                [content_x + field_w + 8.0, search_y, search_btn_w, 36.0],
                if page == Page::Mods && self.catalog.query.trim().starts_with("https://") {
                    "Import .hmod"
                } else {
                    "Search"
                },
                Action::Search,
                true,
            );

            let kind = match page {
                Page::Mods => crate::ha_launcher::client::content_files::Kind::Mods,
                Page::Shaders => crate::ha_launcher::client::content_files::Kind::Shaders,
                _ => crate::ha_launcher::client::content_files::Kind::Packs,
            };
            let sub_y = 140.0 + slide_y;
            button(
                &mut ui,
                &mut self.targets,
                [content_x, sub_y, 114.0, 29.0],
                "Open folder",
                Action::OpenFolder(kind),
                false,
            );
            button(
                &mut ui,
                &mut self.targets,
                [content_x + 122.0, sub_y, 114.0, 29.0],
                "Import file",
                Action::Import(kind),
                false,
            );
            if !compact {
                let status_line = self.error.as_deref().unwrap_or(&self.catalog.status);
                let fitted_status = ui.fit_text(
                    Face::Regular,
                    12.5,
                    status_line,
                    (content_w - 248.0).max(60.0),
                );
                ui.text(
                    Face::Regular,
                    12.5,
                    content_x + 246.0,
                    sub_y + 5.0,
                    my3_muted(),
                    &fitted_status,
                );
            }

            let bundled: Vec<_> = if page == Page::Mods
                && self.catalog.config.mod_source
                    == crate::ha_launcher::shader_catalog::Origin::Horizon
            {
                let query = self.catalog.query.to_lowercase();
                crate::ha_launcher::client::mod_list::ANDROID_BUNDLED
                    .into_iter()
                    .filter(|(id, title, _)| {
                        id.contains(&query) || title.to_lowercase().contains(&query)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let catalog_rows: Vec<_> = self
                .catalog
                .results
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    !(page == Page::Mods
                        && p.source == crate::ha_launcher::browser::SourceId::Horizon
                        && crate::ha_launcher::client::mod_list::ANDROID_BUNDLED
                            .iter()
                            .any(|(id, _, _)| *id == p.id))
                })
                .collect();
            let row_h = 72.0;
            let row_count = bundled.len() + catalog_rows.len();
            let top = 176.0 + slide_y;
            let bottom = h - 46.0;
            self.catalog.scroll = self
                .catalog
                .scroll
                .clamp(0.0, (row_count as f32 * row_h - (bottom - top)).max(0.0));
            self.list_view = Some([
                top,
                bottom,
                (row_count as f32 * row_h - (bottom - top)).max(0.0),
            ]);

            let fallback_icon = page_icon(page);
            ui.set_clip(Some([
                content_x - 2.0,
                top,
                content_w + 4.0,
                (bottom - top).max(1.0),
            ]));

            for (row, (id, title, description)) in bundled.iter().enumerate() {
                let y = top + row as f32 * row_h - self.catalog.scroll;
                let enabled = self.catalog.bundled_enabled.contains(*id);
                let card_rect = [content_x, y, content_w - 118.0, 64.0];
                let btn_rect = [content_x + content_w - 112.0, y + 13.0, 100.0, 38.0];
                self.list_targets
                    .push((card_rect, Action::OpenBundledProject(id)));
                self.list_targets
                    .push((btn_rect, Action::ToggleBundled(id)));
                if y + 64.0 < top || y > bottom {
                    continue;
                }
                ui.rounded(content_x, y, content_w, 64.0, 14.0, my3_card_bg());

                // Project icon: fetched Modrinth PFP if available, else MY3 vector icon badge.
                let drawn_icon = if let Some((iw, ih, rgba)) = self.catalog.icons.get(*id) {
                    ui.image(id, *iw, *ih, rgba, content_x + 10.0, y + 10.0, 44.0, 44.0)
                } else {
                    false
                };
                if !drawn_icon {
                    ui.rounded(
                        content_x + 10.0,
                        y + 10.0,
                        44.0,
                        44.0,
                        12.0,
                        my3_accent_soft(),
                    );
                    ui.icon(
                        fallback_icon,
                        content_x + 21.0,
                        y + 21.0,
                        22.0,
                        my3_accent(),
                    );
                }

                // Badge chip ("Built-in • Tap for info")
                let text_max = (content_w - 190.0).max(80.0);
                let fitted_title = ui.fit_text(Face::SemiBold, 15.0, title, text_max);
                let rich_desc = self
                    .catalog
                    .enriched_summaries
                    .get(*id)
                    .map_or(*description, String::as_str);
                let summary = ui.fit_text(Face::Regular, 12.5, rich_desc, text_max);
                ui.text(
                    Face::SemiBold,
                    15.0,
                    content_x + 64.0,
                    y + 8.0,
                    my3_text(),
                    &fitted_title,
                );
                ui.text(
                    Face::Regular,
                    12.5,
                    content_x + 64.0,
                    y + 28.0,
                    my3_muted(),
                    &summary,
                );
                ui.text(
                    Face::Medium,
                    11.0,
                    content_x + 64.0,
                    y + 45.0,
                    my3_accent(),
                    "Horizon Built-in • Tap for versions, Modrinth info & screenshots",
                );
                if let Some(c) = ui.clip_rect(card_rect) {
                    self.targets.push((c, Action::OpenBundledProject(id)));
                }
                button(
                    &mut ui,
                    &mut self.targets,
                    btn_rect,
                    if enabled { "Installed" } else { "Install" },
                    Action::ToggleBundled(id),
                    !enabled,
                );
            }

            for (row, (i, p)) in catalog_rows.into_iter().enumerate() {
                let y = top + (row + bundled.len()) as f32 * row_h - self.catalog.scroll;
                let download = self.catalog.download_label(p);
                let card_rect = [content_x, y, content_w - 118.0, 64.0];
                let btn_rect = [content_x + content_w - 112.0, y + 13.0, 100.0, 38.0];
                self.list_targets.push((card_rect, Action::OpenProject(i)));
                if download.is_none() {
                    self.list_targets.push((btn_rect, Action::Install(i)));
                }
                if y + 64.0 < top || y > bottom {
                    continue;
                }
                ui.rounded(content_x, y, content_w, 64.0, 14.0, my3_card_bg());

                // Project icon: fetched RGBA icon if ready, else MY3 vector icon badge.
                let drawn_icon = if let Some((iw, ih, rgba)) = self.catalog.icons.get(&p.id) {
                    ui.image(
                        &p.id,
                        *iw,
                        *ih,
                        rgba,
                        content_x + 10.0,
                        y + 10.0,
                        44.0,
                        44.0,
                    )
                } else {
                    false
                };
                if !drawn_icon {
                    ui.rounded(
                        content_x + 10.0,
                        y + 10.0,
                        44.0,
                        44.0,
                        12.0,
                        my3_accent_soft(),
                    );
                    ui.icon(
                        fallback_icon,
                        content_x + 21.0,
                        y + 21.0,
                        22.0,
                        my3_accent(),
                    );
                }

                let text_max = (content_w - 190.0).max(80.0);
                let title = ui.fit_text(Face::SemiBold, 15.0, &p.title, text_max);
                let rich_summary = if crate::ha_launcher::catalog::native_unsupported(p) {
                    "Native .hnmod temporarily unsupported on Android; built-in mods are available."
                } else {
                    self.catalog
                        .enriched_summaries
                        .get(&p.id)
                        .map_or(p.summary.as_str(), String::as_str)
                };
                let summary = ui.fit_text(Face::Regular, 12.5, rich_summary, text_max);
                ui.text(
                    Face::SemiBold,
                    15.0,
                    content_x + 64.0,
                    y + 8.0,
                    my3_text(),
                    &title,
                );
                ui.text(
                    Face::Regular,
                    12.5,
                    content_x + 64.0,
                    y + 28.0,
                    my3_muted(),
                    &summary,
                );
                let meta_tag = if p.downloads > 0 {
                    format!(
                        "{} • {} downloads • Tap for versions & screenshots",
                        p.source.label(),
                        format_downloads(p.downloads)
                    )
                } else {
                    format!(
                        "{} • Tap for versions, description & screenshots",
                        p.source.label()
                    )
                };
                let fitted_meta = ui.fit_text(Face::Medium, 11.0, &meta_tag, text_max);
                ui.text(
                    Face::Medium,
                    11.0,
                    content_x + 64.0,
                    y + 45.0,
                    my3_accent(),
                    &fitted_meta,
                );
                if let Some(c) = ui.clip_rect(card_rect) {
                    self.targets.push((c, Action::OpenProject(i)));
                }

                if let Some(state) = download {
                    ui.rounded(
                        btn_rect[0],
                        btn_rect[1],
                        btn_rect[2],
                        btn_rect[3],
                        19.0,
                        my3_surface_high(),
                    );
                    ui.icon(
                        Icon::Check,
                        btn_rect[0] + 10.0,
                        btn_rect[1] + 11.0,
                        15.0,
                        my3_accent(),
                    );
                    ui.text(
                        Face::Medium,
                        13.0,
                        btn_rect[0] + 28.0,
                        btn_rect[1] + 9.0,
                        my3_text(),
                        &state,
                    );
                    if let Some(c) = ui.clip_rect(btn_rect) {
                        self.targets.push((c, Action::OpenProject(i)));
                    }
                } else {
                    button(
                        &mut ui,
                        &mut self.targets,
                        btn_rect,
                        self.catalog.install_button(p),
                        Action::Install(i),
                        true,
                    );
                }
            }

            ui.set_clip(None);
            let pager_y = h - 42.0;
            button(
                &mut ui,
                &mut self.targets,
                [content_x, pager_y, 102.0, 32.0],
                "Previous",
                Action::Previous,
                false,
            );
            button(
                &mut ui,
                &mut self.targets,
                [content_x + 110.0, pager_y, 102.0, 32.0],
                "Next",
                Action::Next,
                false,
            );
        } else if page == Page::Installed {
            self.draw_installed(&mut ui, content_x, content_w, h, compact, slide_y);
        } else {
            self.draw_settings_page(
                &mut ui, content_x, content_w, h, compact, slide_y, ime_top_dp,
            );
        }

        // Bottom status strip when not in a full-screen progress dialog.
        let in_progress_dialog = (page == Page::Play && self.worker.is_some())
            || (self.catalog.downloading.is_some() && self.catalog.busy());
        if !in_progress_dialog {
            let status = self.error.as_deref().unwrap_or("");
            if !status.is_empty() && !page.is_catalog() {
                let fitted =
                    ui.fit_text(Face::Regular, 12.5, status, (content_w - 116.0).max(60.0));
                ui.text(
                    Face::Regular,
                    12.5,
                    content_x,
                    h - 32.0,
                    my3_muted(),
                    &fitted,
                );
            }
            if page == Page::Settings
                && self.catalog.settings_category == SettingsCategory::Overview
            {
                button(
                    &mut ui,
                    &mut self.targets,
                    [w - 118.0, h - 38.0, 92.0, 28.0],
                    "GitHub",
                    Action::Repository,
                    false,
                );
            }
        }

        // Material You 3 Project Detail Modal (Versions, Modrinth Description, Gallery Screenshots)
        if self.catalog.project_modal.is_some() {
            self.draw_project_modal(&mut ui, w, h);
        }

        if self.login.visible {
            self.list_targets.clear();
            self.list_view = None;
            self.login.draw(
                &mut ui,
                &mut self.targets,
                &self.catalog.config.name,
                self.catalog.editing,
                self.anim.modal_anim,
            );
        }
        if let Some(chooser) = &mut self.chooser {
            chooser.draw(&mut ui, &mut self.targets, self.anim.modal_anim);
            self.list_targets = chooser.navigation(ui.w);
            self.list_view = Some(chooser.viewport(ui.h));
        }
        if let Some([top, bottom, maximum]) = self.list_view
            && maximum > 0.0
            && bottom > top
            && self.catalog.project_modal.is_none()
        {
            let scroll = self
                .chooser
                .as_ref()
                .map_or(self.catalog.scroll, |c| c.scroll);
            let height = bottom - top;
            let thumb = (height * height / (height + maximum)).max(20.0).min(height);
            let y = top + (height - thumb) * (scroll / maximum).clamp(0.0, 1.0);
            ui.rounded(w - 10.0, top, 4.0, height, 2.0, my3_border());
            ui.rounded(w - 10.0, y, 4.0, thumb, 2.0, my3_muted());
        }
        if self.catalog.fm_modal.is_some() {
            self.draw_fm_modal(&mut ui, w, h, ime_top_dp);
        }
        if self.diagnostics_modal_open {
            self.draw_diagnostics_summary_modal(&mut ui, w, h);
        }
        if self.setup_destination_open {
            self.targets.clear();
            self.list_targets.clear();
            self.list_view = None;
            ui.fill(
                0.0,
                0.0,
                w,
                h,
                crate::ha_launcher::client::hud::rgba(0, 0, 0, 180),
            );
            let width = (w - 32.0).min(440.0);
            let x = (w - width) * 0.5;
            let y = (h - 176.0) * 0.5;
            ui.rounded(x, y, width, 176.0, 20.0, my3_surface());
            ui.border(x, y, width, 176.0, 20.0, my3_border());
            ui.text(
                Face::SemiBold,
                20.0,
                x + 22.0,
                y + 21.0,
                my3_text(),
                "Set up Starling",
            );
            ui.text(
                Face::Regular,
                14.0,
                x + 22.0,
                y + 56.0,
                my3_muted(),
                "What should open after setup?",
            );
            ui.text(
                Face::Regular,
                13.0,
                x + 22.0,
                y + 81.0,
                my3_muted(),
                "Change this later in Settings > Launcher.",
            );
            let bw = (width - 64.0) / 3.0;
            for (index, (label, action, primary)) in [
                ("Cancel", Action::Dismiss, false),
                (
                    "Launcher",
                    Action::ChooseSetupDestination(false),
                    !self.catalog.config.open_directly,
                ),
                (
                    "Game",
                    Action::ChooseSetupDestination(true),
                    self.catalog.config.open_directly,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                button(
                    &mut ui,
                    &mut self.targets,
                    [x + 22.0 + index as f32 * (bw + 10.0), y + 112.0, bw, 42.0],
                    label,
                    action,
                    primary,
                );
            }
        }
        if self.exit_confirmation {
            self.targets.clear();
            self.list_targets.clear();
            self.list_view = None;
            let modal_t = self.anim.modal_anim.clamp(0.2, 1.0);
            let scale_in = 0.94 + 0.06 * modal_t;
            let width = (w - 32.0).min(360.0) * scale_in;
            let x = (w - width) * 0.5;
            let y = (h - 160.0) * 0.5 + (1.0 - modal_t) * 8.0;
            ui.rounded(x, y, width, 160.0, 20.0, my3_surface());
            ui.border(x, y, width, 160.0, 20.0, my3_border());
            ui.text(
                Face::SemiBold,
                20.0,
                x + 22.0,
                y + 24.0,
                my3_text(),
                "Exit Starling?",
            );
            let bw = (width - 52.0) * 0.5;
            button(
                &mut ui,
                &mut self.targets,
                [x + 20.0, y + 94.0, bw, 42.0],
                "Cancel",
                Action::Dismiss,
                false,
            );
            button(
                &mut ui,
                &mut self.targets,
                [x + 32.0 + bw, y + 94.0, bw, 42.0],
                "Exit",
                Action::ConfirmExit,
                true,
            );
        }
        if let Some(action) = self.pending_focus.take() {
            self.focus = self.targets.iter().position(|(_, a)| *a == action);
        }
        if let Some(index) = self.focus
            && let Some(([x, y, w, h], _)) = self.targets.get(index)
        {
            ui.border(*x - 2.0, *y - 2.0, *w + 4.0, *h + 4.0, 12.0, my3_accent());
            self.cursor = (
                f64::from((x + w / 2.0 + ui.ox) * ui.density),
                f64::from((y + h / 2.0 + ui.oy) * ui.density),
            );
        }
        crate::ha_launcher::documents::draw_ui(&mut ui);
        if !self.anim.intro_done {
            if self.anim.intro_elapsed >= 1.55 {
                self.anim.intro_done = true;
            } else {
                ui.draw_horizon_intro(self.anim.intro_elapsed, 1.0, "");
                self.targets.clear();
                self.list_targets.clear();
                self.targets.push(([0.0, 0.0, w, h], Action::SkipIntro));
            }
        }
        ui.finish();

        if !r.render(&game::loading_frame(&b))? && !b.patches.is_empty() {
            // A suspended/lost surface skips the frame, including its glyph
            // uploads. Rebuild them next time instead of caching invisible text.
            crate::ha_launcher::client::ui_theme::reset_atlas();
        }
        Ok(())
    }

    /// Material Design 3 Library & Content Manager with two top sub-views:
    /// View 1: `InstalledSubTab::Library` (Search, Category Filter Pills, Sort, Rich M3 Cards)
    /// View 2: `InstalledSubTab::FileManager` (Real filesystem manager with Back/Forward history,
    /// Breadcrumbs, Multi-select, Copy/Cut/Paste, Import, Export, Rename, New Folder, Delete, Details)
    fn draw_installed(
        &mut self,
        ui: &mut Ui,
        content_x: f32,
        content_w: f32,
        h: f32,
        compact: bool,
        slide_y: f32,
    ) {
        use crate::ha_launcher::catalog::{InstalledFilter, InstalledSubTab};
        use crate::ha_launcher::client::content_files::Kind;

        if self.catalog.installed_sub_tab == InstalledSubTab::Library {
            // Row 1: Search filter input + Sort selector + Quick Import CTA
            let row1_y = 54.0 + slide_y;
            let sort_w = if compact { 96.0 } else { 114.0 };
            let imp_w = if compact { 78.0 } else { 94.0 };
            let search_w = (content_w - sort_w - imp_w - 14.0).max(100.0);
            let search_r = ui.text_field(
                content_x,
                row1_y,
                search_w,
                34.0,
                "",
                &self.catalog.installed_query,
                "Search installed mods, packs & shaders...",
                self.catalog.editing == Some("installed_search"),
            );
            self.targets
                .push((search_r, Action::Field("installed_search")));

            let sort_r = [content_x + search_w + 7.0, row1_y, sort_w, 34.0];
            button(
                ui,
                &mut self.targets,
                sort_r,
                self.catalog.installed_sort.label(),
                Action::CycleInstalledSort,
                false,
            );

            let import_kind = match self.catalog.installed_filter {
                InstalledFilter::Mods | InstalledFilter::All => Kind::Mods,
                InstalledFilter::Packs => Kind::Packs,
                InstalledFilter::Shaders => Kind::Shaders,
            };
            let imp_r = [content_x + search_w + sort_w + 14.0, row1_y, imp_w, 34.0];
            button(
                ui,
                &mut self.targets,
                imp_r,
                "+ Import",
                Action::Import(import_kind),
                true,
            );

            // Row 2: Category filter pills (All, Mods, Resource Packs, Shaders)
            let row2_y = 102.0 + slide_y;
            let pill_gap = 6.0;
            let pill_w = ((content_w - pill_gap * 3.0) / 4.0).max(64.0);
            for (i, filter) in InstalledFilter::ALL.into_iter().enumerate() {
                let count = self
                    .catalog
                    .local
                    .iter()
                    .filter(|item| filter.matches(item.kind))
                    .count();
                let lbl = if compact && filter == InstalledFilter::Packs {
                    format!("Packs ({count})")
                } else {
                    format!("{} ({count})", filter.label())
                };
                let pr = [
                    content_x + i as f32 * (pill_w + pill_gap),
                    row2_y,
                    pill_w,
                    28.0,
                ];
                button(
                    ui,
                    &mut self.targets,
                    pr,
                    &lbl,
                    Action::SetInstalledFilter(filter),
                    self.catalog.installed_filter == filter,
                );
            }

            // Filtered items list
            let q = self.catalog.installed_query.trim().to_lowercase();
            let filtered: Vec<(usize, crate::ha_launcher::catalog::LocalItem)> = self
                .catalog
                .local
                .iter()
                .cloned()
                .enumerate()
                .filter(|(_, item)| {
                    self.catalog.installed_filter.matches(item.kind)
                        && (q.is_empty()
                            || item.title.to_lowercase().contains(&q)
                            || item.file.to_lowercase().contains(&q)
                            || item.subtitle.to_lowercase().contains(&q))
                })
                .collect();

            let top = 172.0 + slide_y;
            let bottom = h - 42.0;
            if filtered.is_empty() {
                self.list_view = None;
                let card_h = (bottom - top - 8.0).clamp(110.0, 176.0);
                ui.rounded(content_x, top, content_w, card_h, 18.0, my3_surface());
                ui.rounded(
                    content_x + 20.0,
                    top + 18.0,
                    42.0,
                    42.0,
                    12.0,
                    my3_accent_soft(),
                );
                ui.icon(
                    Icon::Installed,
                    content_x + 30.0,
                    top + 28.0,
                    22.0,
                    my3_accent(),
                );
                ui.text(
                    Face::SemiBold,
                    16.0,
                    content_x + 74.0,
                    top + 18.0,
                    my3_text(),
                    if self.catalog.local.is_empty() {
                        "No local add-ons installed yet"
                    } else {
                        "No installed add-ons match your filter"
                    },
                );
                ui.hint_line(
                    content_x + 74.0,
                    top + 42.0,
                    (content_w - 92.0).max(80.0),
                    "Import .hmod/.jar mods, .zip resource packs, or shader packs — or browse files in File Manager.",
                    my3_muted(),
                );
                let cta_y = top + card_h - 46.0;
                let cta_w = ((content_w - 56.0) / 3.0).clamp(88.0, 168.0);
                button(
                    ui,
                    &mut self.targets,
                    [content_x + 20.0, cta_y, cta_w, 34.0],
                    "Import Mod",
                    Action::Import(Kind::Mods),
                    true,
                );
                button(
                    ui,
                    &mut self.targets,
                    [content_x + 28.0 + cta_w, cta_y, cta_w, 34.0],
                    "Import Pack",
                    Action::Import(Kind::Packs),
                    false,
                );
                button(
                    ui,
                    &mut self.targets,
                    [content_x + 36.0 + cta_w * 2.0, cta_y, cta_w, 34.0],
                    "File Manager",
                    Action::SetInstalledSubTab(InstalledSubTab::FileManager),
                    false,
                );
                return;
            }

            let row_h = 68.0;
            let total_h = filtered.len() as f32 * row_h;
            let max_scroll = (total_h - (bottom - top)).max(0.0);
            self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
            self.list_view = Some([top, bottom, max_scroll]);

            ui.set_clip(Some([
                content_x - 2.0,
                top,
                content_w + 4.0,
                (bottom - top).max(1.0),
            ]));
            for (row_idx, (orig_idx, item)) in filtered.into_iter().enumerate() {
                let y = top + row_idx as f32 * row_h - self.catalog.scroll;
                let card_h = 62.0;
                let act = 36.0;
                let delete_r = [content_x + content_w - 10.0 - act, y + 13.0, act, act];
                let export_r = [delete_r[0] - 8.0 - act, y + 13.0, act, act];
                let switch_x = export_r[0] - 12.0 - 52.0;
                let toggle_r = [switch_x - 2.0, y + 12.0, 56.0, 38.0];
                self.list_targets
                    .push((toggle_r, Action::ToggleLocal(orig_idx)));
                self.list_targets
                    .push((export_r, Action::ExportLocal(orig_idx)));
                self.list_targets
                    .push((delete_r, Action::DeleteLocal(orig_idx)));

                if y + card_h < top || y > bottom {
                    continue;
                }
                ui.rounded(content_x, y, content_w, card_h, 16.0, my3_card_bg());

                // Left file-type icon + badge pill (MOD / PACK / SHADER)
                let kind_icon = match item.kind {
                    Kind::Mods => Icon::Mods,
                    Kind::Packs => Icon::Packs,
                    Kind::Shaders => Icon::Shaders,
                };
                ui.rounded(
                    content_x + 10.0,
                    y + 9.0,
                    44.0,
                    44.0,
                    12.0,
                    if item.enabled {
                        my3_accent_soft()
                    } else {
                        my3_surface_high()
                    },
                );
                ui.icon(
                    kind_icon,
                    content_x + 22.0,
                    y + 15.0,
                    20.0,
                    if item.enabled {
                        my3_accent()
                    } else {
                        my3_muted()
                    },
                );
                ui.centered_fit(
                    Face::SemiBold,
                    8.0,
                    [content_x + 11.0, y + 36.0, 42.0, 14.0],
                    if item.enabled {
                        my3_accent()
                    } else {
                        my3_muted()
                    },
                    item.badge,
                );

                // Status badge pill ("ACTIVE" vs "OFF")
                let status_str = if item.enabled { "ACTIVE" } else { "OFF" };
                let status_w = if item.enabled { 48.0 } else { 34.0 };
                let text_x = content_x + 64.0;
                let max_title_w = (content_w - 228.0 - status_w).max(60.0);
                let fitted_title = ui.fit_text(Face::SemiBold, 14.5, &item.title, max_title_w);
                let title_w = ui.text(
                    Face::SemiBold,
                    14.5,
                    text_x,
                    y + 9.0,
                    my3_text(),
                    &fitted_title,
                );
                let badge_x = text_x + title_w + 8.0;
                ui.rounded(
                    badge_x,
                    y + 11.0,
                    status_w,
                    18.0,
                    9.0,
                    if item.enabled {
                        my3_accent_soft()
                    } else {
                        my3_surface_high()
                    },
                );
                ui.centered_fit(
                    Face::SemiBold,
                    8.5,
                    [badge_x, y + 11.0, status_w, 18.0],
                    if item.enabled {
                        my3_accent()
                    } else {
                        my3_muted()
                    },
                    status_str,
                );

                ui.text_clipped(
                    Face::Regular,
                    11.5,
                    text_x,
                    y + 34.0,
                    (content_w - 228.0).max(70.0),
                    my3_muted(),
                    &item.subtitle,
                );

                // Enable/Disable M3 switch + Export & Delete icon buttons
                ui.m3_switch(toggle_r[0] + 2.0, y + 17.0, item.enabled);
                if let Some(c) = ui.clip_rect(toggle_r) {
                    self.targets.push((c, Action::ToggleLocal(orig_idx)));
                }
                icon_button(
                    ui,
                    &mut self.targets,
                    export_r,
                    Icon::Share,
                    Action::ExportLocal(orig_idx),
                    my3_surface_high(),
                    my3_text(),
                );
                icon_button(
                    ui,
                    &mut self.targets,
                    delete_r,
                    Icon::Trash,
                    Action::DeleteLocal(orig_idx),
                    my3_surface_high(),
                    my3_text(),
                );
            }
            ui.set_clip(None);
            return;
        }

        // ---- Sub-View 2: Integrated Mini File Manager (`InstalledSubTab::FileManager`) ----
        // Row 1: Back, Forward, Up + Clickable Breadcrumb Trail + Import & New Folder CTAs
        let nav_y = 94.0 + slide_y;
        let nav_btn_w = 32.0;
        let has_back = !self.catalog.fm_back_stack.is_empty();
        let has_fwd = !self.catalog.fm_forward_stack.is_empty();
        let has_up = !self.catalog.fm_current_dir.is_empty();
        button(
            ui,
            &mut self.targets,
            [content_x, nav_y, nav_btn_w, 30.0],
            "←",
            Action::FmBack,
            has_back,
        );
        button(
            ui,
            &mut self.targets,
            [content_x + 36.0, nav_y, nav_btn_w, 30.0],
            "→",
            Action::FmForward,
            has_fwd,
        );
        button(
            ui,
            &mut self.targets,
            [content_x + 72.0, nav_y, nav_btn_w, 30.0],
            "↑",
            Action::FmUp,
            has_up,
        );

        let right_cta_w = if compact { 148.0 } else { 172.0 };
        let imp_btn_w = (right_cta_w - 6.0) * 0.48;
        let new_folder_w = right_cta_w - 6.0 - imp_btn_w;
        button(
            ui,
            &mut self.targets,
            [content_x + content_w - right_cta_w, nav_y, imp_btn_w, 30.0],
            "Import",
            Action::FmImportHere,
            true,
        );
        button(
            ui,
            &mut self.targets,
            [
                content_x + content_w - new_folder_w,
                nav_y,
                new_folder_w,
                30.0,
            ],
            "+ Folder",
            Action::FmOpenNewFolder,
            false,
        );

        // Clickable Breadcrumb Bar between Up button and Right CTAs
        let bc_x = content_x + 110.0;
        let bc_w = (content_x + content_w - right_cta_w - 8.0 - bc_x).max(60.0);
        ui.rounded(bc_x, nav_y, bc_w, 30.0, 10.0, my3_surface());
        ui.border(bc_x, nav_y, bc_w, 30.0, 10.0, my3_border());
        let mut cur_bx = bc_x + 6.0;
        let root_lbl = format!("P{}", self.catalog.config.profile + 1);
        let root_bw = (ui.measure(Face::SemiBold, 11.5, &root_lbl) + 12.0).min(bc_w - 10.0);
        let root_br = [cur_bx, nav_y + 4.0, root_bw, 22.0];
        ui.rounded(
            root_br[0],
            root_br[1],
            root_br[2],
            root_br[3],
            6.0,
            if self.catalog.fm_current_dir.is_empty() {
                my3_accent_soft()
            } else {
                my3_surface_high()
            },
        );
        ui.centered_fit(Face::SemiBold, 11.0, root_br, my3_accent(), &root_lbl);
        self.targets.push((root_br, Action::FmBreadcrumb(0)));
        cur_bx += root_bw + 4.0;

        if !self.catalog.fm_current_dir.is_empty() {
            let parts: Vec<&str> = self
                .catalog
                .fm_current_dir
                .split('/')
                .filter(|s| !s.is_empty())
                .collect();
            for (idx, seg) in parts.iter().enumerate() {
                if cur_bx + 28.0 > bc_x + bc_w {
                    break;
                }
                ui.text(Face::Regular, 11.0, cur_bx, nav_y + 7.0, my3_muted(), "/");
                cur_bx += 8.0;
                let avail = (bc_x + bc_w - 6.0 - cur_bx).max(24.0);
                let fit_seg = ui.fit_text(Face::Medium, 11.0, seg, (avail - 10.0).max(16.0));
                let seg_w = (ui.measure(Face::Medium, 11.0, &fit_seg) + 10.0).min(avail);
                let seg_r = [cur_bx, nav_y + 4.0, seg_w, 22.0];
                let is_last = idx + 1 == parts.len();
                ui.rounded(
                    seg_r[0],
                    seg_r[1],
                    seg_r[2],
                    seg_r[3],
                    6.0,
                    if is_last {
                        my3_accent_soft()
                    } else {
                        my3_surface_high()
                    },
                );
                ui.centered_fit(
                    Face::Medium,
                    11.0,
                    seg_r,
                    if is_last { my3_text() } else { my3_muted() },
                    &fit_seg,
                );
                self.targets.push((seg_r, Action::FmBreadcrumb(idx + 1)));
                cur_bx += seg_w + 4.0;
            }
        }

        // Row 2: Quick Root Folder Pills (Root, Worlds, Mods, Packs, Shaders, Controls, Shots, Reports)
        let root_y = 128.0 + slide_y;
        let root_dirs = crate::ha_launcher::document_store::FM_ROOT_DIRS;
        let r_gap = 4.0;
        let r_w = ((content_w - r_gap * (root_dirs.len() as f32 - 1.0)) / root_dirs.len() as f32)
            .max(38.0);
        for (i, (rel, label)) in root_dirs.iter().enumerate() {
            let rx = content_x + i as f32 * (r_w + r_gap);
            let active = self.catalog.fm_current_dir == *rel
                || (!rel.is_empty()
                    && self
                        .catalog
                        .fm_current_dir
                        .strip_prefix(*rel)
                        .is_some_and(|rest| rest.starts_with('/')));
            button(
                ui,
                &mut self.targets,
                [rx, root_y, r_w, 26.0],
                label,
                Action::FmNavigateRoot(rel),
                active,
            );
        }

        // Row 3: Multi-Select & Clipboard Action Toolbar
        let tool_y = 158.0 + slide_y;
        let sel_count = self.catalog.fm_selected.len();
        let clip_count = self
            .catalog
            .fm_clipboard
            .as_ref()
            .map_or(0, |(v, _)| v.len());
        let paste_label = if clip_count > 0 {
            format!("Paste ({clip_count})")
        } else {
            "Paste".into()
        };
        let del_label = if sel_count > 0 {
            format!("Delete ({sel_count})")
        } else {
            "Delete".into()
        };
        let tools: [(&str, Action, bool); 8] = [
            ("All", Action::FmSelectAll, false),
            ("Clear", Action::FmClearSelection, false),
            ("Copy", Action::FmCopy, sel_count > 0),
            ("Cut", Action::FmCut, sel_count > 0),
            (&paste_label, Action::FmPaste, clip_count > 0),
            ("Rename", Action::FmOpenRenameSelected, sel_count == 1),
            ("Export", Action::FmExportSelected, sel_count > 0),
            (&del_label, Action::FmRequestDeleteSelected, sel_count > 0),
        ];
        let t_gap = 4.0;
        let t_w = ((content_w - t_gap * (tools.len() as f32 - 1.0)) / tools.len() as f32).max(38.0);
        for (i, (lbl, act, hi)) in tools.into_iter().enumerate() {
            let tx = content_x + i as f32 * (t_w + t_gap);
            button(ui, &mut self.targets, [tx, tool_y, t_w, 26.0], lbl, act, hi);
        }

        // Scrollable File & Directory Rows
        let top = 190.0 + slide_y;
        let bottom = h - 42.0;
        if self.catalog.fm_entries.is_empty() {
            self.list_view = None;
            let empty_h = (bottom - top - 8.0).clamp(96.0, 152.0);
            ui.rounded(content_x, top, content_w, empty_h, 16.0, my3_surface());
            ui.icon(
                Icon::Folder,
                content_x + 20.0,
                top + 20.0,
                24.0,
                my3_accent(),
            );
            ui.text(
                Face::SemiBold,
                15.0,
                content_x + 54.0,
                top + 18.0,
                my3_text(),
                "This folder is empty",
            );
            ui.hint_line(
                content_x + 54.0,
                top + 40.0,
                (content_w - 72.0).max(80.0),
                "Use Import to copy files from Android storage, + Folder to create a directory, or Paste from clipboard.",
                my3_muted(),
            );
            return;
        }

        let row_h = 52.0;
        let total_h = self.catalog.fm_entries.len() as f32 * row_h;
        let max_scroll = (total_h - (bottom - top)).max(0.0);
        self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
        self.list_view = Some([top, bottom, max_scroll]);

        ui.set_clip(Some([
            content_x - 2.0,
            top,
            content_w + 4.0,
            (bottom - top).max(1.0),
        ]));
        let entries_snapshot = self.catalog.fm_entries.clone();
        for (idx, entry) in entries_snapshot.iter().enumerate() {
            let y = top + idx as f32 * row_h - self.catalog.scroll;
            let card_h = 46.0;
            let selected = self.catalog.fm_selected.contains(&entry.rel_path);
            let check_r = [content_x + 6.0, y + 7.0, 32.0, 32.0];
            let actions_w = if compact { 164.0 } else { 204.0 };
            let open_r = [
                content_x + 40.0,
                y,
                (content_w - 44.0 - actions_w).max(60.0),
                card_h,
            ];
            let btn_w = (actions_w - 14.0) / 3.0;
            let info_r = [content_x + content_w - actions_w, y + 8.0, btn_w, 30.0];
            let ren_r = [info_r[0] + btn_w + 4.0, y + 8.0, btn_w, 30.0];
            let del_r = [ren_r[0] + btn_w + 4.0, y + 8.0, btn_w, 30.0];

            self.list_targets.push((open_r, Action::FmOpenEntry(idx)));
            self.list_targets
                .push((check_r, Action::FmToggleSelect(idx)));
            self.list_targets.push((info_r, Action::FmOpenDetails(idx)));
            self.list_targets.push((ren_r, Action::FmOpenRename(idx)));
            self.list_targets
                .push((del_r, Action::FmRequestDeleteSingle(idx)));

            if y + card_h < top || y > bottom {
                continue;
            }
            ui.rounded(
                content_x,
                y,
                content_w,
                card_h,
                12.0,
                if selected {
                    my3_nav_active()
                } else {
                    my3_card_bg()
                },
            );
            ui.border(
                content_x,
                y,
                content_w,
                card_h,
                12.0,
                if selected {
                    my3_accent()
                } else {
                    my3_card_border()
                },
            );

            ui.m3_checkbox(content_x + 11.0, y + 13.0, 20.0, selected, "");
            if let Some(c) = ui.clip_rect(check_r) {
                self.targets.push((c, Action::FmToggleSelect(idx)));
            }

            let entry_icon = if entry.is_dir {
                Icon::Folder
            } else if entry.name.ends_with(".hmod") || entry.name.ends_with(".jar") {
                Icon::Mods
            } else if entry.name.ends_with(".hshader") {
                Icon::Shaders
            } else if entry.name.ends_with(".zip") {
                Icon::Packs
            } else {
                Icon::FileText
            };
            ui.rounded(
                content_x + 38.0,
                y + 7.0,
                32.0,
                32.0,
                9.0,
                if entry.is_dir {
                    my3_accent_soft()
                } else {
                    my3_surface_high()
                },
            );
            ui.icon(
                entry_icon,
                content_x + 46.0,
                y + 15.0,
                16.0,
                if entry.is_dir {
                    my3_accent()
                } else {
                    my3_text()
                },
            );

            let tx = content_x + 78.0;
            let max_tw = (content_w - 86.0 - actions_w).max(50.0);
            ui.text_clipped(
                Face::SemiBold,
                13.5,
                tx,
                y + 5.0,
                max_tw,
                my3_text(),
                &entry.name,
            );
            let meta_line = if entry.is_dir {
                format!("Folder  •  {} item(s)  •  Tap to open", entry.size_bytes)
            } else {
                format!(
                    "{}  •  {}  •  {}",
                    entry.kind_label,
                    crate::ha_launcher::catalog::format_file_size(entry.size_bytes),
                    crate::ha_launcher::document_store::format_timestamp_utc(entry.modified_secs)
                )
            };
            ui.text_clipped(
                Face::Regular,
                10.5,
                tx,
                y + 24.0,
                max_tw,
                my3_muted(),
                &meta_line,
            );
            if let Some(c) = ui.clip_rect(open_r) {
                self.targets.push((c, Action::FmOpenEntry(idx)));
            }

            button(
                ui,
                &mut self.targets,
                info_r,
                "Details",
                Action::FmOpenDetails(idx),
                false,
            );
            button(
                ui,
                &mut self.targets,
                ren_r,
                "Rename",
                Action::FmOpenRename(idx),
                false,
            );
            button(
                ui,
                &mut self.targets,
                del_r,
                "Delete",
                Action::FmRequestDeleteSingle(idx),
                false,
            );
        }
        ui.set_clip(None);
    }

    /// Modal dialogs for the Integrated Mini File Manager:
    /// - Mandatory Delete Confirmation (`FmModal::ConfirmDelete`)
    /// - Rename with `Ui::text_field` & path-traversal validation (`FmModal::Rename`)
    /// - Create New Folder with `Ui::text_field` (`FmModal::NewFolder`)
    /// - View File Details with metadata & read-only text preview (`FmModal::Details`)
    fn draw_fm_modal(&mut self, ui: &mut Ui, w: f32, h: f32, ime_top_dp: Option<f32>) {
        let Some(modal) = self.catalog.fm_modal.clone() else {
            return;
        };
        self.targets.clear();
        self.list_targets.clear();
        self.list_view = None;

        let modal_t = self.anim.modal_anim.clamp(0.2, 1.0);
        let _ = modal_t;

        match modal {
            crate::ha_launcher::catalog::FmModal::ConfirmDelete { paths } => {
                let mw = (w - 32.0).min(420.0);
                let mh = 190.0;
                let mx = (w - mw) * 0.5;
                let my = (h - mh) * 0.5;
                ui.rounded(mx, my, mw, mh, 20.0, my3_surface());
                ui.border(mx, my, mw, mh, 20.0, my3_border());
                ui.icon(Icon::Trash, mx + 20.0, my + 20.0, 22.0, my3_accent());
                let title = if paths.len() == 1 {
                    "Delete selected item?".to_owned()
                } else {
                    format!("Delete {} selected items?", paths.len())
                };
                ui.text(
                    Face::SemiBold,
                    18.0,
                    mx + 50.0,
                    my + 18.0,
                    my3_text(),
                    &title,
                );
                let preview_names = paths.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                ui.text_clipped(
                    Face::Medium,
                    12.5,
                    mx + 20.0,
                    my + 54.0,
                    mw - 40.0,
                    my3_accent(),
                    &preview_names,
                );
                ui.hint_line(
                    mx + 20.0,
                    my + 80.0,
                    mw - 40.0,
                    "This permanently deletes the selected file(s) from this profile and cannot be undone.",
                    my3_muted(),
                );
                let bw = (mw - 52.0) * 0.5;
                button(
                    ui,
                    &mut self.targets,
                    [mx + 20.0, my + mh - 54.0, bw, 38.0],
                    "Cancel",
                    Action::FmCloseModal,
                    false,
                );
                button(
                    ui,
                    &mut self.targets,
                    [mx + 32.0 + bw, my + mh - 54.0, bw, 38.0],
                    "Confirm Delete",
                    Action::FmConfirmDelete,
                    true,
                );
            }
            crate::ha_launcher::catalog::FmModal::Rename { target_rel } => {
                let mw = (w - 32.0).min(430.0);
                let mh = 196.0;
                let mx = (w - mw) * 0.5;
                let mut my = (h - mh) * 0.5;
                if let Some(ime_y) = ime_top_dp {
                    my = my.min((ime_y - mh - 8.0).max(6.0));
                }
                ui.rounded(mx, my, mw, mh, 20.0, my3_surface());
                ui.border(mx, my, mw, mh, 20.0, my3_border());
                ui.text(
                    Face::SemiBold,
                    18.0,
                    mx + 20.0,
                    my + 16.0,
                    my3_text(),
                    "Rename File or Folder",
                );
                ui.hint_line(
                    mx + 20.0,
                    my + 42.0,
                    mw - 40.0,
                    &format!("Target: /{target_rel} (Slashes and '..' are rejected)"),
                    my3_muted(),
                );
                let field_r = ui.text_field(
                    mx + 20.0,
                    my + 68.0,
                    mw - 40.0,
                    48.0,
                    "NEW NAME",
                    &self.catalog.fm_input_text,
                    "Enter new filename",
                    self.catalog.editing == Some("fm_rename"),
                );
                self.targets.push((field_r, Action::Field("fm_rename")));
                let bw = (mw - 52.0) * 0.5;
                button(
                    ui,
                    &mut self.targets,
                    [mx + 20.0, my + mh - 52.0, bw, 38.0],
                    "Cancel",
                    Action::FmCloseModal,
                    false,
                );
                button(
                    ui,
                    &mut self.targets,
                    [mx + 32.0 + bw, my + mh - 52.0, bw, 38.0],
                    "Save Name",
                    Action::FmSubmitRename,
                    true,
                );
            }
            crate::ha_launcher::catalog::FmModal::NewFolder => {
                let mw = (w - 32.0).min(430.0);
                let mh = 196.0;
                let mx = (w - mw) * 0.5;
                let mut my = (h - mh) * 0.5;
                if let Some(ime_y) = ime_top_dp {
                    my = my.min((ime_y - mh - 8.0).max(6.0));
                }
                ui.rounded(mx, my, mw, mh, 20.0, my3_surface());
                ui.border(mx, my, mw, mh, 20.0, my3_border());
                ui.text(
                    Face::SemiBold,
                    18.0,
                    mx + 20.0,
                    my + 16.0,
                    my3_text(),
                    "Create New Folder",
                );
                let loc = if self.catalog.fm_current_dir.is_empty() {
                    "/".to_owned()
                } else {
                    format!("/{}", self.catalog.fm_current_dir)
                };
                ui.hint_line(
                    mx + 20.0,
                    my + 42.0,
                    mw - 40.0,
                    &format!("Location: {loc}"),
                    my3_muted(),
                );
                let field_r = ui.text_field(
                    mx + 20.0,
                    my + 68.0,
                    mw - 40.0,
                    48.0,
                    "FOLDER NAME",
                    &self.catalog.fm_input_text,
                    "Enter folder name",
                    self.catalog.editing == Some("fm_new_folder"),
                );
                self.targets.push((field_r, Action::Field("fm_new_folder")));
                let bw = (mw - 52.0) * 0.5;
                button(
                    ui,
                    &mut self.targets,
                    [mx + 20.0, my + mh - 52.0, bw, 38.0],
                    "Cancel",
                    Action::FmCloseModal,
                    false,
                );
                button(
                    ui,
                    &mut self.targets,
                    [mx + 32.0 + bw, my + mh - 52.0, bw, 38.0],
                    "Create Folder",
                    Action::FmSubmitNewFolder,
                    true,
                );
            }
            crate::ha_launcher::catalog::FmModal::Details(details) => {
                let mw = (w - 36.0).min(560.0);
                let mh = (h - 32.0).min(340.0);
                let mx = (w - mw) * 0.5;
                let my = (h - mh) * 0.5;
                ui.rounded(mx, my, mw, mh, 20.0, my3_surface());
                ui.border(mx, my, mw, mh, 20.0, my3_border());
                ui.text_clipped(
                    Face::SemiBold,
                    17.5,
                    mx + 20.0,
                    my + 14.0,
                    mw - 80.0,
                    my3_text(),
                    &details.name,
                );
                let close_r = [mx + mw - 50.0, my + 12.0, 34.0, 34.0];
                icon_action_button(
                    ui,
                    &mut self.targets,
                    close_r,
                    my3_surface_high(),
                    Icon::Close,
                    Action::FmCloseModal,
                );

                let meta_summary = format!(
                    "Path: /{}  •  Kind: {}  •  Size: {} ({} bytes)  •  Modified: {}",
                    details.rel_path,
                    details.kind_label,
                    crate::ha_launcher::catalog::format_file_size(details.size_bytes),
                    details.size_bytes,
                    details.modified_label
                );
                ui.hint_line(mx + 20.0, my + 40.0, mw - 40.0, &meta_summary, my3_accent());
                ui.rounded(mx + 18.0, my + 62.0, mw - 36.0, 1.0, 0.0, my3_border());

                let box_y = my + 70.0;
                let box_h = (mh - 126.0).max(60.0);
                ui.rounded(mx + 18.0, box_y, mw - 36.0, box_h, 12.0, my3_card_bg());
                ui.border(mx + 18.0, box_y, mw - 36.0, box_h, 12.0, my3_card_border());
                ui.set_clip(Some([mx + 22.0, box_y + 4.0, mw - 44.0, box_h - 8.0]));
                for (i, line) in details.preview_lines.iter().enumerate() {
                    let ly = box_y + 8.0 + i as f32 * 16.0;
                    if ly + 14.0 > box_y + box_h {
                        break;
                    }
                    ui.text_clipped(Face::Mono, 10.5, mx + 26.0, ly, mw - 52.0, my3_text(), line);
                }
                ui.set_clip(None);

                let btn_y = my + mh - 46.0;
                if let Some(entry_idx) = self
                    .catalog
                    .fm_entries
                    .iter()
                    .position(|e| e.rel_path == details.rel_path)
                {
                    let bw = (mw - 56.0) / 4.0;
                    button(
                        ui,
                        &mut self.targets,
                        [mx + 18.0, btn_y, bw, 34.0],
                        "Rename",
                        Action::FmOpenRename(entry_idx),
                        false,
                    );
                    button(
                        ui,
                        &mut self.targets,
                        [mx + 24.0 + bw, btn_y, bw, 34.0],
                        "Export",
                        Action::FmExportSingle(entry_idx),
                        false,
                    );
                    button(
                        ui,
                        &mut self.targets,
                        [mx + 30.0 + bw * 2.0, btn_y, bw, 34.0],
                        "Delete",
                        Action::FmRequestDeleteSingle(entry_idx),
                        false,
                    );
                    button(
                        ui,
                        &mut self.targets,
                        [mx + 36.0 + bw * 3.0, btn_y, bw, 34.0],
                        "Done",
                        Action::FmCloseModal,
                        true,
                    );
                } else {
                    button(
                        ui,
                        &mut self.targets,
                        [mx + mw - 128.0, btn_y, 110.0, 34.0],
                        "Close",
                        Action::FmCloseModal,
                        true,
                    );
                }
            }
        }
    }

    /// Material You 3 project sheet: the project's info beside its versions on wide screens,
    /// stacked with the info fixed on top on phones. No scrim, no border: a flat full-screen
    /// sheet over the launcher.
    fn draw_project_modal(&mut self, ui: &mut Ui, w: f32, h: f32) {
        // The install label asks the catalog about the project the modal is showing, so work it out
        // before the modal is borrowed mutably for drawing.
        let Some(install_label) = self.catalog.project_modal.as_ref().map(|modal| {
            let version = modal
                .versions
                .get(modal.selected_version)
                .map_or_else(|| "Latest".to_owned(), |v| v.number.clone());
            if let Some(bundled) = modal.bundled_id {
                if self.catalog.bundled_enabled.contains(bundled) {
                    "Installed (Tap to Disable)".to_owned()
                } else {
                    format!("Enable Built-in ({version})")
                }
            } else if crate::ha_launcher::catalog::native_unsupported(&modal.project) {
                "Native .hnmod temporarily unsupported on Android".to_owned()
            } else if let Some(state) = self.catalog.download_label(&modal.project) {
                state
            } else {
                format!("Download {} ({version})", modal.project.kind.label())
            }
        }) else {
            return;
        };
        let Some(modal) = &mut self.catalog.project_modal else {
            return;
        };
        self.targets.clear();
        self.list_targets.clear();

        let page = self.catalog.page;
        let slide = (1.0 - self.anim.modal_anim.clamp(0.0, 1.0)) * 10.0;

        // Full-screen sheet: no scrim, no border, just the launcher's own background.
        ui.rounded(0.0, 0.0, w, h, 0.0, my3_bg());

        let pad = 16.0;
        let header_y = 10.0 + slide;
        let header_h = 44.0;

        // Header row: a bare back button, the project title, the install action.
        let back = [pad - 4.0, header_y, header_h, header_h];
        ui.icon(
            Icon::ArrowLeft,
            back[0] + (back[2] - 22.0) * 0.5,
            back[1] + (back[3] - 22.0) * 0.5,
            22.0,
            my3_text(),
        );
        self.targets.push((back, Action::CloseProjectModal));

        let title_x = back[0] + back[2] + 8.0;
        let install_w = ((w - title_x - pad) * 0.5).clamp(132.0, 300.0);
        let install_rect = [w - pad - install_w, header_y, install_w, header_h];
        let title_w = (install_rect[0] - 12.0 - title_x).max(48.0);
        let fitted_title = ui.fit_text(Face::SemiBold, 18.5, &modal.project.title, title_w);
        ui.text(
            Face::SemiBold,
            18.5,
            title_x,
            header_y + (header_h - 18.5 * 1.45) * 0.5,
            my3_text(),
            &fitted_title,
        );
        button(
            ui,
            &mut self.targets,
            install_rect,
            &install_label,
            Action::InstallModalProject,
            true,
        );

        // One rule under the header is the sheet's only divider.
        let body_top = header_y + header_h + 14.0;
        let body_bottom = h - 14.0;
        ui.rounded(
            pad,
            header_y + header_h + 7.0,
            w - pad * 2.0,
            1.0,
            0.0,
            my3_border(),
        );

        let body_h = (body_bottom - body_top).max(80.0);
        let content_w = w - pad * 2.0;
        let icon = self
            .catalog
            .icons
            .get(&modal.project.id)
            .map(|(iw, ih, rgba)| (*iw, *ih, rgba.as_slice()));

        if content_w > 700.0 {
            // Two columns, as Zalith's addon screen: project info on the left
            // (its projectUIWeight) and the versions on the right (versionsUIWeight).
            let gap = 16.0;
            let left_w = (content_w - gap) * 0.3;
            let right_w = content_w - gap - left_w;
            Self::draw_project_info(ui, [pad, body_top, left_w, body_h], modal, icon, page);
            let view = Self::draw_project_versions(
                ui,
                [pad + left_w + gap, body_top, right_w, body_h],
                modal,
                &mut self.list_targets,
                &mut self.targets,
            );
            modal.scroll = modal.scroll.clamp(0.0, view[2]);
            self.list_view = Some(view);
        } else {
            // Narrow: the info is a fixed band on top; only the versions scroll.
            let info_h = (body_h * 0.38)
                .clamp(150.0, 260.0)
                .min((body_h - 132.0).max(100.0));
            Self::draw_project_info(ui, [pad, body_top, content_w, info_h], modal, icon, page);
            let list_y = body_top + info_h + 12.0;
            let view = Self::draw_project_versions(
                ui,
                [pad, list_y, content_w, body_bottom - list_y],
                modal,
                &mut self.list_targets,
                &mut self.targets,
            );
            modal.scroll = modal.scroll.clamp(0.0, view[2]);
            self.list_view = Some(view);
        }
    }

    /// The project's own panel: icon, title, author/downloads/license, description and
    /// gallery screenshots, drawn as a flat tonal card and clipped to `rect`.
    fn draw_project_info(
        ui: &mut Ui,
        rect: [f32; 4],
        modal: &crate::ha_launcher::catalog::ProjectModal,
        icon: Option<(u32, u32, &[u8])>,
        page: Page,
    ) {
        let [x, y, w, h] = rect;
        if w < 40.0 || h < 40.0 {
            return;
        }
        ui.rounded(x, y, w, h, 20.0, my3_surface());
        let p = 16.0;
        let ix = x + p;
        let iw = (w - p * 2.0).max(40.0);
        let bottom = y + h - p;
        let mut cy = y + p;

        // Header: icon, title and the author/downloads/license line. A tall panel centres
        // them over a large icon; a short band (the narrow stack) keeps a compact row.
        let roomy = h >= 340.0;
        if roomy {
            let size = (iw * 0.28).clamp(56.0, 72.0);
            let icon_x = ix + (iw - size) * 0.5;
            let drawn = icon.is_some_and(|(iw_px, ih_px, rgba)| {
                ui.image(
                    &modal.project.id,
                    iw_px,
                    ih_px,
                    rgba,
                    icon_x,
                    cy,
                    size,
                    size,
                )
            });
            if !drawn {
                ui.rounded(icon_x, cy, size, size, 16.0, my3_accent_soft());
                let glyph = (size * 0.42).clamp(20.0, 30.0);
                ui.icon(
                    page_icon(page),
                    icon_x + (size - glyph) * 0.5,
                    cy + (size - glyph) * 0.5,
                    glyph,
                    my3_accent(),
                );
            }
            cy += size + 10.0;

            let fitted = ui.fit_text(Face::SemiBold, 18.0, &modal.project.title, iw);
            let tw = ui.measure(Face::SemiBold, 18.0, &fitted);
            ui.text(
                Face::SemiBold,
                18.0,
                ix + (iw - tw) * 0.5,
                cy,
                my3_text(),
                &fitted,
            );
            cy += 26.0;

            let meta = Self::project_meta_line(modal);
            let fitted = ui.fit_text(Face::Regular, 12.5, &meta, iw);
            let mw = ui.measure(Face::Regular, 12.5, &fitted);
            ui.text(
                Face::Regular,
                12.5,
                ix + (iw - mw) * 0.5,
                cy,
                my3_muted(),
                &fitted,
            );
            cy += 24.0;
        } else {
            let size = 52.0f32.min((h * 0.3).max(32.0));
            let drawn = icon.is_some_and(|(iw_px, ih_px, rgba)| {
                ui.image(&modal.project.id, iw_px, ih_px, rgba, ix, cy, size, size)
            });
            if !drawn {
                ui.rounded(ix, cy, size, size, 14.0, my3_accent_soft());
                let glyph = (size * 0.46).clamp(18.0, 26.0);
                ui.icon(
                    page_icon(page),
                    ix + (size - glyph) * 0.5,
                    cy + (size - glyph) * 0.5,
                    glyph,
                    my3_accent(),
                );
            }
            let tx = ix + size + 12.0;
            let tw = (iw - size - 12.0).max(40.0);
            let fitted = ui.fit_text(Face::SemiBold, 17.0, &modal.project.title, tw);
            ui.text(Face::SemiBold, 17.0, tx, cy + 2.0, my3_text(), &fitted);
            let meta = Self::project_meta_line(modal);
            let fitted = ui.fit_text(Face::Regular, 12.0, &meta, tw);
            ui.text(Face::Regular, 12.0, tx, cy + 27.0, my3_muted(), &fitted);
            cy += size.max(52.0) + 10.0;
        }

        if cy + 18.0 > bottom {
            return;
        }
        ui.text(Face::SemiBold, 14.0, ix, cy, my3_text(), "About Project");
        cy += 22.0;

        // Reserve the first screenshot only when three description lines still fit.
        let shot_h = (iw * 0.56).clamp(60.0, 132.0);
        let shot_block = 30.0 + shot_h + 8.0;
        let reserve = if !modal.screenshots.is_empty() && bottom - cy - shot_block >= 3.0 * 18.5 {
            shot_block
        } else {
            0.0
        };
        let desc_lines = wrap_text_lines(ui, Face::Regular, 13.0, &modal.description, iw);
        let desc_max = (((bottom - cy - reserve) / 18.5).floor().max(0.0) as usize).min(12);
        for line in desc_lines.iter().take(desc_max) {
            ui.text(Face::Regular, 13.0, ix, cy, my3_text(), line);
            cy += 18.5;
        }

        if reserve > 0.0 && cy + shot_block <= bottom {
            let (caption, sw, sh, rgba) = &modal.screenshots[0];
            cy += 4.0;
            ui.text(Face::SemiBold, 14.0, ix, cy, my3_text(), "Screenshots");
            cy += 22.0;
            ui.rounded(ix, cy, iw, shot_h, 14.0, my3_card_bg());
            let key = format!("shot:{}:0", modal.project.id);
            let _ = ui.image(
                &key,
                *sw,
                *sh,
                rgba,
                ix + 3.0,
                cy + 3.0,
                iw - 6.0,
                shot_h - 22.0,
            );
            let cap = ui.fit_text(Face::Regular, 11.0, caption, iw - 12.0);
            ui.text(
                Face::Regular,
                11.0,
                ix + 6.0,
                cy + shot_h - 17.0,
                my3_muted(),
                &cap,
            );
        }
    }

    /// The versions panel: a fixed header and the selectable version rows in a scroll
    /// area. Returns `[top, bottom, max_scroll]` for the shared scroll wiring.
    fn draw_project_versions(
        ui: &mut Ui,
        rect: [f32; 4],
        modal: &crate::ha_launcher::catalog::ProjectModal,
        list_targets: &mut Vec<([f32; 4], Action)>,
        targets: &mut Vec<([f32; 4], Action)>,
    ) -> [f32; 3] {
        let [x, y, w, h] = rect;
        let h = h.max(60.0);
        ui.rounded(x, y, w, h, 20.0, my3_surface());
        let p = 16.0;
        let ix = x + p;
        let iw = (w - p * 2.0).max(60.0);
        let top = y + p;
        let bottom = y + h - p;

        ui.text(
            Face::SemiBold,
            15.0,
            ix,
            top,
            my3_text(),
            "Available Versions",
        );
        let list_top = top + 26.0;
        let row_h = 52.0;
        let gap = 8.0;
        let count = modal.versions.len() as f32;
        let content_h = if count > 0.0 {
            count * row_h + (count - 1.0) * gap
        } else {
            0.0
        };
        let max_scroll = (content_h - (bottom - list_top).max(0.0)).max(0.0);
        let scroll = modal.scroll.clamp(0.0, max_scroll);

        ui.set_clip(Some([
            x + 4.0,
            list_top,
            w - 8.0,
            (bottom - list_top).max(1.0),
        ]));
        for (v_idx, ver) in modal.versions.iter().enumerate() {
            let ry = list_top + v_idx as f32 * (row_h + gap) - scroll;
            let row = [ix, ry, iw, row_h];
            list_targets.push((row, Action::SelectModalVersion(v_idx)));
            if ry + row_h < list_top || ry > bottom {
                continue;
            }
            let selected = modal.selected_version == v_idx;
            ui.rounded(
                ix,
                ry,
                iw,
                row_h,
                16.0,
                if selected {
                    my3_accent_soft()
                } else {
                    my3_card_bg()
                },
            );
            let ver_title = format!(
                "{}v{}  •  MC {}  ({})",
                if selected { "● " } else { "○ " },
                ver.number,
                ver.game_versions.first().map_or("26.3", String::as_str),
                if ver.loaders.is_empty() {
                    modal.project.source.label().to_owned()
                } else {
                    ver.loaders.join(", ")
                }
            );
            let fitted_v = ui.fit_text(Face::Medium, 13.5, &ver_title, iw - 24.0);
            ui.text(
                Face::Medium,
                13.5,
                ix + 12.0,
                ry + (row_h - 13.5 * 1.45) * 0.5,
                if selected { my3_text() } else { my3_muted() },
                &fitted_v,
            );
            if let Some(c) = ui.clip_rect(row) {
                targets.push((c, Action::SelectModalVersion(v_idx)));
            }
        }
        ui.set_clip(None);

        [list_top, bottom, max_scroll]
    }

    /// The author, downloads, license and sync state, as the project header shows them.
    fn project_meta_line(modal: &crate::ha_launcher::catalog::ProjectModal) -> String {
        let mut parts = vec![format!("by {}", modal.author)];
        if modal.downloads > 0 {
            parts.push(format!("{} downloads", format_downloads(modal.downloads)));
        }
        if !modal.license.is_empty() {
            parts.push(modal.license.clone());
        }
        if modal.loading {
            parts.push("Syncing Modrinth details...".into());
        }
        parts.join("  •  ")
    }

    fn draw_diagnostics_summary_modal(&mut self, ui: &mut Ui, w: f32, h: f32) {
        self.targets.clear();
        self.list_targets.clear();
        self.list_view = None;

        let modal_t = self.anim.modal_anim.clamp(0.25, 1.0);
        ui.rounded(
            0.0,
            0.0,
            w,
            h,
            0.0,
            crate::ha_launcher::client::hud::rgba(4, 6, 14, (198.0 * modal_t) as u8),
        );

        let mw = (w - 28.0).clamp(320.0, 560.0);
        let mh = (h - 24.0).clamp(248.0, 356.0);
        let mx = (w - mw) * 0.5;
        let my = (h - mh) * 0.5 + (1.0 - modal_t) * 10.0;

        ui.rounded(
            mx + 2.0,
            my + 6.0,
            mw,
            mh,
            22.0,
            crate::ha_launcher::client::hud::rgba(0, 0, 0, 175),
        );
        ui.rounded(mx, my, mw, mh, 22.0, my3_surface());
        ui.border(mx, my, mw, mh, 22.0, my3_accent());

        // Header icon & title
        ui.rounded(mx + 18.0, my + 14.0, 36.0, 36.0, 11.0, my3_accent_soft());
        ui.icon(Icon::Terminal, mx + 27.0, my + 23.0, 18.0, my3_accent());
        ui.text(
            Face::SemiBold,
            17.0,
            mx + 64.0,
            my + 13.0,
            my3_text(),
            "Diagnostics & Runtime Health Summary",
        );
        ui.text(
            Face::Regular,
            11.5,
            mx + 64.0,
            my + 33.0,
            my3_muted(),
            "Live renderer pipeline, profile state, error log & telemetry status",
        );

        ui.rounded(mx + 16.0, my + 58.0, mw - 32.0, 1.0, 0.0, my3_border());

        // 2x2 Metric Grid Cards
        let c = &self.catalog.config;
        let gx = mx + 18.0;
        let gw = mw - 36.0;
        let half_w = (gw - 10.0) * 0.5;
        let card1_y = my + 68.0;
        let card2_y = card1_y + 52.0;

        let gpu_txt = format!(
            "{}  •  {}% Scale  •  {}",
            c.renderer.label(),
            c.game_render_scale(&self.home).percent(),
            c.device.display_label()
        );
        let prof_txt = format!(
            "Profile {}  •  UI {}  •  {}",
            c.profile + 1,
            c.ui_scale_label(),
            c.input_host.label()
        );
        let anim_txt = format!(
            "Launcher Anim: {}  •  Game Anim: {}",
            if c.disable_launcher_animations {
                "OFF"
            } else {
                "ON"
            },
            if c.disable_game_animations {
                "OFF"
            } else {
                "ON"
            }
        );
        let perf_txt = format!(
            "SuperPerf: {}  •  FastUpload: {}  •  ADPF: {}",
            if c.super_perf_mode { "ON" } else { "OFF" },
            if c.fast_chunk_upload { "ON" } else { "OFF" },
            if c.device.performance_hints {
                "ON"
            } else {
                "OFF"
            }
        );

        for (r_idx, (title, val, x_off, y_pos)) in [
            ("GRAPHICS & DISPLAY PIPELINE", gpu_txt.as_str(), gx, card1_y),
            (
                "ACTIVE PROFILE & INPUT HOST",
                prof_txt.as_str(),
                gx + half_w + 10.0,
                card1_y,
            ),
            ("ANIMATION & MOTION STATE", anim_txt.as_str(), gx, card2_y),
            (
                "PERFORMANCE & UPLOAD BOOST",
                perf_txt.as_str(),
                gx + half_w + 10.0,
                card2_y,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let _ = r_idx;
            ui.rounded(x_off, y_pos, half_w, 46.0, 12.0, my3_card_bg());
            ui.border(x_off, y_pos, half_w, 46.0, 12.0, my3_card_border());
            ui.text(
                Face::SemiBold,
                9.5,
                x_off + 10.0,
                y_pos + 6.0,
                my3_accent(),
                title,
            );
            let fit_v = ui.fit_text(Face::Medium, 11.2, val, half_w - 20.0);
            ui.text(
                Face::Medium,
                11.2,
                x_off + 10.0,
                y_pos + 23.0,
                my3_text(),
                &fit_v,
            );
        }

        // Summary & Error Log Box
        let log_y = card2_y + 54.0;
        let log_h = (mh - (log_y - my) - 60.0).max(52.0);
        ui.rounded(gx, log_y, gw, log_h, 12.0, my3_card_bg());
        ui.border(gx, log_y, gw, log_h, 12.0, my3_card_border());

        let summary_str = crate::ha_launcher::diagnostics::summary(&self.home);
        let err_str = std::fs::read_to_string(self.home.join("android-error.txt"))
            .ok()
            .map(|e| crate::ha_launcher::diagnostics::redact(&e))
            .unwrap_or_else(|| {
                "None — last session exited cleanly with zero unhandled errors.".into()
            });

        ui.text(
            Face::SemiBold,
            10.0,
            gx + 12.0,
            log_y + 6.0,
            my3_accent(),
            "DIAGNOSTICS SUMMARY & LAST HANDLED ERROR",
        );
        let fit_sum = ui.fit_text(Face::Regular, 11.0, &summary_str, gw - 24.0);
        ui.text(
            Face::Regular,
            11.0,
            gx + 12.0,
            log_y + 22.0,
            my3_text(),
            &fit_sum,
        );
        let fit_err = ui.fit_text(
            Face::Mono,
            10.2,
            &format!("Last Error: {err_str}"),
            gw - 24.0,
        );
        ui.text(
            Face::Mono,
            10.2,
            gx + 12.0,
            log_y + 39.0,
            my3_muted(),
            &fit_err,
        );

        // Bottom Action Buttons: Close | Open Reports | Export ZIP
        let btn_y = my + mh - 46.0;
        let bw3 = (gw - 16.0) / 3.0;
        button(
            ui,
            &mut self.targets,
            [gx, btn_y, bw3, 36.0],
            "Close",
            Action::CloseDiagnosticsSummary,
            false,
        );
        button(
            ui,
            &mut self.targets,
            [gx + bw3 + 8.0, btn_y, bw3, 36.0],
            "Open Reports",
            Action::OpenReportsFolder,
            false,
        );
        button(
            ui,
            &mut self.targets,
            [gx + (bw3 + 8.0) * 2.0, btn_y, bw3, 36.0],
            "Export ZIP",
            Action::ExportDiagnostics,
            true,
        );
    }

    /// Revamped Settings tab matching `45062.jpg` with 2-column MY3 category cards
    /// and dedicated sub-pages for Video, Launcher, Controls, Experimental, and Diagnostics.
    #[allow(clippy::too_many_arguments)]
    /// The account's character (its fetched skin, else Steve) rendered once per
    /// account/skin and drawn into the rect: the home dock's and the accounts page's preview.
    fn draw_character_preview(
        &mut self,
        ui: &mut Ui,
        has_account: bool,
        name: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) {
        if h <= 40.0 || w <= 40.0 {
            return;
        }
        let fetched = if has_account {
            crate::ha_launcher::skin_head::body_skin(name)
        } else {
            None
        };
        let key = format!("{}:{}", name, u8::from(fetched.is_some()));
        let stale = !matches!(&self.dock_preview, Some((k, _, _, _)) if *k == key);
        if stale {
            let skin = fetched.unwrap_or_else(crate::ha_launcher::skin_head::steve_skin);
            let img = crate::ha_launcher::skins::preview::render(
                &skin,
                None,
                crate::ha_launcher::skins::Model::Classic,
                crate::ha_launcher::skins::preview::Camera::default(),
                [240, 300],
            );
            self.dock_preview = Some((key.clone(), img.width(), img.height(), img.into_raw()));
        }
        if let Some((_, iw, ih, raw)) = &self.dock_preview {
            let mut dh = h.min(230.0).max(80.0);
            let mut dw = dh * (*iw as f32 / *ih as f32);
            if dw > w {
                dw = w;
                dh = dw * (*ih as f32 / *iw as f32);
            }
            ui.image(
                &format!("dock-preview:{key}"),
                *iw,
                *ih,
                raw,
                x + (w - dw) * 0.5,
                y + (h - dh) * 0.5,
                dw,
                dh,
            );
        }
    }

    /// Zalith's account manager: character preview and Add account on the left, the
    /// account list (radio rows with refresh and a more menu) on the right.
    fn draw_accounts_page(
        &mut self,
        ui: &mut Ui,
        content_x: f32,
        content_w: f32,
        h: f32,
        slide_y: f32,
    ) {
        let top_y = 62.0 + slide_y;
        let bottom = h - 16.0;
        let wide = content_w > 560.0;
        let account_name = self
            .login
            .profile
            .clone()
            .unwrap_or_else(|| self.catalog.config.name.clone());
        let has_account = self.login.selected_key.is_some();
        let left_w = if wide { 300.0 } else { content_w };
        let btn_h = 52.0;
        let preview_top = top_y + 8.0;
        let (preview_h, btn_y, list_y) = if wide {
            let by = bottom - btn_h;
            ((by - 12.0 - preview_top).max(0.0), by, top_y)
        } else {
            let by = preview_top + 150.0 + 12.0;
            (150.0, by, by + btn_h + 12.0)
        };
        self.draw_character_preview(
            ui,
            has_account,
            &account_name,
            content_x,
            preview_top,
            left_w,
            preview_h,
        );
        button(
            ui,
            &mut self.targets,
            [content_x, btn_y, left_w, btn_h],
            "Add account",
            Action::AddAccount,
            true,
        );

        let list_x = if wide {
            content_x + left_w + 12.0
        } else {
            content_x
        };
        let list_w = content_w - (list_x - content_x);
        let list_h = bottom - list_y;
        ui.rounded(list_x, list_y, list_w, list_h, 20.0, my3_surface());
        let inner_x = list_x + 12.0;
        let inner_w = (list_w - 24.0).max(120.0);
        let inner_top = list_y + 12.0;
        let inner_bottom = bottom - 12.0;
        let players = self.login.players.clone();
        let row_h = 64.0;
        let gap = 10.0;
        let max_scroll =
            ((players.len() as f32 * (row_h + gap)).max(0.0) - (inner_bottom - inner_top))
                .max(0.0);
        self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
        self.list_view = Some([inner_top, inner_bottom, max_scroll]);
        if players.is_empty() {
            ui.centered_fit(
                Face::SemiBold,
                15.0,
                [inner_x, inner_top + 48.0, inner_w, 24.0],
                my3_muted(),
                "No accounts yet",
            );
            ui.centered_fit(
                Face::Regular,
                13.0,
                [inner_x, inner_top + 76.0, inner_w, 20.0],
                my3_muted(),
                "Tap Add account to sign in or play offline",
            );
            return;
        }
        ui.set_clip(Some([
            inner_x - 2.0,
            inner_top,
            inner_w + 4.0,
            (inner_bottom - inner_top).max(1.0),
        ]));
        let mut popup: Option<([f32; 4], String)> = None;
        for (i, player) in players.iter().enumerate() {
            let ry = inner_top + i as f32 * (row_h + gap) - self.catalog.scroll;
            if ry + row_h < inner_top || ry > inner_bottom {
                continue;
            }
            let key = player.key();
            let name = player.name().to_owned();
            let selected = self.login.selected_key.as_deref() == Some(key.as_str());
            ui.rounded(
                inner_x,
                ry,
                inner_w,
                row_h,
                16.0,
                if selected {
                    my3_surface_high()
                } else {
                    my3_card_bg()
                },
            );
            let radio = 22.0;
            let rcy = ry + (row_h - radio) * 0.5;
            ui.rounded(inner_x + 14.0, rcy, radio, radio, radio * 0.5, my3_surface());
            ui.border(
                inner_x + 14.0,
                rcy,
                radio,
                radio,
                radio * 0.5,
                if selected {
                    my3_accent()
                } else {
                    my3_border()
                },
            );
            if selected {
                ui.rounded(
                    inner_x + 14.0 + radio * 0.28,
                    rcy + radio * 0.28,
                    radio * 0.44,
                    radio * 0.44,
                    radio * 0.22,
                    my3_accent(),
                );
            }
            ui.avatar_head_2d(inner_x + 48.0, ry + (row_h - 42.0) * 0.5, 42.0, &name);
            let tx = inner_x + 48.0 + 42.0 + 12.0;
            let text_w = (inner_w - (tx - inner_x) - 92.0).max(60.0);
            let fitted_name = ui.fit_text(Face::SemiBold, 14.5, &name, text_w);
            ui.text(Face::SemiBold, 14.5, tx, ry + 13.0, my3_text(), &fitted_name);
            let detail = match player {
                starling_account::Player::Account(a) => match a.provider {
                    crate::ha_launcher::account::Provider::Ely => "Ely.by",
                    crate::ha_launcher::account::Provider::Microsoft => "Microsoft account",
                },
                starling_account::Player::Offline(_) => "Offline profile",
            };
            ui.text(Face::Regular, 12.0, tx, ry + 38.0, my3_muted(), detail);
            self.targets
                .push(([inner_x, ry, inner_w, row_h], Action::SelectPlayer(PlayerKey::new(&key))));
            if matches!(player, starling_account::Player::Account(_)) {
                let rr = [inner_x + inner_w - 88.0, ry + (row_h - 36.0) * 0.5, 36.0, 36.0];
                ui.icon(Icon::Refresh, rr[0] + 8.0, rr[1] + 8.0, 20.0, my3_text());
                self.targets.push((rr, Action::RefreshPlayer(PlayerKey::new(&key))));
            }
            let mr = [inner_x + inner_w - 44.0, ry + (row_h - 36.0) * 0.5, 36.0, 36.0];
            ui.icon(Icon::MoreVert, mr[0] + 8.0, mr[1] + 8.0, 20.0, my3_text());
            self.targets
                .push((mr, Action::AccountMenu(PlayerKey::new(&key))));
            if self.login.menu_for.as_deref() == Some(key.as_str())
                || self.login.confirm_delete.as_deref() == Some(key.as_str())
            {
                popup = Some(([inner_x, ry, inner_w, row_h], key.clone()));
            }
        }
        ui.set_clip(None);

        if let Some((row_rect, key)) = popup {
            let confirming = self.login.confirm_delete.as_deref() == Some(key.as_str());
            let name = players
                .iter()
                .find(|pl| pl.key() == key)
                .map(|pl| pl.name().to_owned())
                .unwrap_or_default();
            // Outside tap closes (pushed before the popup items, so they win).
            self.targets
                .push(([list_x, list_y, list_w, list_h], Action::CloseAccountMenu));
            if confirming {
                let pw = 280.0;
                let ph = 118.0;
                let px = (row_rect[0] + row_rect[2] - pw - 8.0)
                    .clamp(list_x + 8.0, (list_x + list_w - pw - 8.0).max(list_x + 8.0));
                let mut py = row_rect[1] + row_rect[3] + 6.0;
                if py + ph > inner_bottom {
                    py = (row_rect[1] - ph - 6.0).max(inner_top);
                }
                ui.rounded(
                    px + 3.0,
                    py + 5.0,
                    pw,
                    ph,
                    16.0,
                    crate::ha_launcher::client::hud::rgba(0, 0, 0, 70),
                );
                ui.rounded(px, py, pw, ph, 16.0, my3_surface_high());
                let title = ui.fit_text(
                    Face::SemiBold,
                    14.5,
                    &format!("Delete {name}?"),
                    pw - 32.0,
                );
                ui.text(Face::SemiBold, 14.5, px + 16.0, py + 14.0, my3_text(), &title);
                ui.text(
                    Face::Regular,
                    12.0,
                    px + 16.0,
                    py + 38.0,
                    my3_muted(),
                    "This removes the account from this device.",
                );
                button(
                    ui,
                    &mut self.targets,
                    [px + 16.0, py + ph - 48.0, 104.0, 36.0],
                    "Cancel",
                    Action::CloseAccountMenu,
                    false,
                );
                button(
                    ui,
                    &mut self.targets,
                    [px + pw - 120.0, py + ph - 48.0, 104.0, 36.0],
                    "Delete",
                    Action::DeletePlayer(PlayerKey::new(&key)),
                    true,
                );
            } else {
                let pw = 190.0;
                let ph = 92.0;
                let px = (row_rect[0] + row_rect[2] - pw - 8.0)
                    .clamp(list_x + 8.0, (list_x + list_w - pw - 8.0).max(list_x + 8.0));
                let mut py = row_rect[1] + row_rect[3] + 6.0;
                if py + ph > inner_bottom {
                    py = (row_rect[1] - ph - 6.0).max(inner_top);
                }
                ui.rounded(
                    px + 3.0,
                    py + 5.0,
                    pw,
                    ph,
                    16.0,
                    crate::ha_launcher::client::hud::rgba(0, 0, 0, 70),
                );
                ui.rounded(px, py, pw, ph, 16.0, my3_surface_high());
                let items: [(Icon, &str, Action); 2] = [
                    (Icon::Copy, "Copy UUID", Action::CopyPlayerUuid(PlayerKey::new(&key))),
                    (Icon::Trash, "Delete", Action::ConfirmDeletePlayer(PlayerKey::new(&key))),
                ];
                for (i, (icon, label, action)) in items.into_iter().enumerate() {
                    let iy = py + 8.0 + i as f32 * 40.0;
                    ui.icon(icon, px + 14.0, iy + 10.0, 20.0, my3_text());
                    ui.text(Face::Medium, 14.0, px + 44.0, iy + 11.0, my3_text(), label);
                    self.targets.push(([px, iy, pw, 40.0], action));
                }
            }
        }
    }

    fn draw_settings_page(
        &mut self,
        ui: &mut Ui,
        content_x: f32,
        content_w: f32,
        h: f32,
        compact: bool,
        slide_y: f32,
        ime_top_dp: Option<f32>,
    ) {
        let cat = self.catalog.settings_category;
        if cat == SettingsCategory::Overview {
            ui.text(
                Face::SemiBold,
                20.0,
                content_x,
                62.0 + slide_y,
                my3_text(),
                "Settings",
            );

            let cards: [(Icon, &str, &str, Action); 5] = [
                (
                    Icon::Monitor,
                    "Video Settings",
                    "Rendering, resolution and performance",
                    Action::SettingsCat(SettingsCategory::Video),
                ),
                (
                    Icon::Gamepad,
                    "Controls",
                    "HUD touch layout, buttons and sensitivity",
                    Action::SettingsCat(SettingsCategory::Controls),
                ),
                (
                    Icon::Gear,
                    "Launcher Settings",
                    "Theme customization, DPI scale & preferences",
                    Action::SettingsCat(SettingsCategory::Launcher),
                ),
                (
                    Icon::Flask,
                    "Experimental Stuff",
                    "Unstable features. We put the weird shit here.",
                    Action::SettingsCat(SettingsCategory::Experimental),
                ),
                (
                    Icon::Terminal,
                    "Diagnostics",
                    "Logs, device info and troubleshooting",
                    Action::SettingsCat(SettingsCategory::Diagnostics),
                ),
            ];

            // One grouped tonal card of rows (Zalith's settings shape): icon in a tonal
            // circle, title + subtitle, chevron. No borders, no inner dividers.
            let rows_top = 96.0 + slide_y;
            let gap = 4.0;
            let row_h = (((h - 52.0 - rows_top - 16.0) - gap * 4.0) / 5.0).clamp(44.0, 56.0);
            let group_w = content_w.min(760.0);
            let group_x = content_x + ((content_w - group_w) * 0.5).max(0.0);
            let group_h = 16.0 + 5.0 * row_h + 4.0 * gap;
            ui.rounded(group_x, rows_top, group_w, group_h, 20.0, my3_surface());

            for (idx, (icon, title, subtitle, action)) in cards.into_iter().enumerate() {
                let ry = rows_top + 8.0 + idx as f32 * (row_h + gap);
                let rx = group_x + 8.0;
                let rw = group_w - 16.0;
                let rect = [rx, ry, rw, row_h];
                ui.rounded(rx, ry, rw, row_h, 14.0, my3_card_bg());
                let circle = 36.0;
                ui.rounded(
                    rx + 10.0,
                    ry + (row_h - circle) * 0.5,
                    circle,
                    circle,
                    circle * 0.5,
                    my3_surface_high(),
                );
                ui.icon(
                    icon,
                    rx + 10.0 + (circle - 20.0) * 0.5,
                    ry + (row_h - 20.0) * 0.5,
                    20.0,
                    my3_accent(),
                );
                let text_x = rx + 58.0;
                let text_max = (rw - 104.0).max(60.0);
                let fitted_title = ui.fit_text(Face::SemiBold, 15.0, title, text_max);
                let fitted_sub = ui.fit_text(Face::Regular, 12.5, subtitle, text_max);
                ui.text(
                    Face::SemiBold,
                    15.0,
                    text_x,
                    ry + (row_h - 40.0) * 0.5,
                    my3_text(),
                    &fitted_title,
                );
                ui.text(
                    Face::Regular,
                    12.5,
                    text_x,
                    ry + (row_h - 40.0) * 0.5 + 21.0,
                    my3_muted(),
                    &fitted_sub,
                );
                ui.icon(
                    Icon::ArrowRight,
                    rx + rw - 32.0,
                    ry + (row_h - 17.0) * 0.5,
                    17.0,
                    my3_muted(),
                );
                self.list_targets.push((rect, action));
                self.targets.push((rect, action));
            }
            return;
        }

        let list_top = 62.0 + slide_y;
        let list_bottom = h - 42.0;

        let game_home = self.catalog.config.game_home(&self.home);
        let opts =
            crate::ha_launcher::client::settings::Settings::load(&game_home.join("options.txt"));
        let touch_cfg = crate::ha_launcher::client::touch::Settings::load_from(
            &game_home.join("horizon-touch.json"),
        );

        match cat {
            SettingsCategory::Video => {
                let c = &self.catalog.config;
                let extra_ime = if ime_top_dp.is_some() { 180.0 } else { 0.0 };
                let renderer_str = format!("{} v", c.renderer.label());
                let res_pct = opts.horizon.resolution_scale;
                let res_frac = (res_pct - 25) as f32 / 175.0;
                let res_str = if self.catalog.editing == Some("render_scale") {
                    self.catalog.render_scale_text.clone()
                } else {
                    format!("{res_pct}%")
                };
                let hz_str = format!("{} v", c.device.display_label());
                let rd_str = format!("{} chunks", opts.render_distance);
                let rd_frac = ((opts.render_distance - 2) as f32 / 30.0).clamp(0.0, 1.0);
                let sd_str = format!("{} chunks", opts.simulation_distance);
                let sd_frac = ((opts.simulation_distance - 5) as f32 / 27.0).clamp(0.0, 1.0);
                let fov_str = format!("{:.0}°", opts.fov);
                let fov_frac = ((opts.fov - 30.0) / 80.0).clamp(0.0, 1.0);
                let preset_str = format!("{} ›", capitalize(&opts.graphics_preset));
                let fps_str = if opts.max_fps >= 260 {
                    "Unlimited ›".to_owned()
                } else {
                    format!("{} FPS ›", opts.max_fps)
                };
                let game_anim_off = c.disable_game_animations || touch_cfg.disable_game_animations;

                let mut rows = vec![
                    (
                        "Display",
                        "Hardware GPU backend, 3D resolution scale, refresh rate & display geometry",
                        SettingControl::SectionHeader(c.renderer.label(), Icon::Monitor),
                    ),
                    (
                        "Rendering backend (Vulkan / GLES)",
                        "Hardware GPU driver pipeline used when launching Minecraft",
                        SettingControl::Button(&renderer_str, Action::Renderer, true),
                    ),
                    (
                        "Client resolution scale",
                        "3D framebuffer resolution percentage (also adjustable live in-game via Floating Menu)",
                        if self.catalog.editing == Some("render_scale") {
                            SettingControl::TextField {
                                label: "SCALE %",
                                value: &self.catalog.render_scale_text,
                                hint: "25 - 200%",
                                active: true,
                                action: Action::Field("render_scale"),
                            }
                        } else {
                            SettingControl::Slider {
                                value_label: &res_str,
                                fraction: res_frac,
                                minus_action: Action::RenderScaleDelta(-5),
                                plus_action: Action::RenderScaleDelta(5),
                            }
                        },
                    ),
                    (
                        "Display refresh rate",
                        "Preferred Android screen refresh rate (60Hz / 90Hz / 120Hz)",
                        SettingControl::Button(&hz_str, Action::DisplayHz, false),
                    ),
                    (
                        "Immersive fullscreen",
                        "Hide Android system navigation bars during launcher and gameplay",
                        SettingControl::Toggle(c.screen.immersive, Action::Immersive),
                    ),
                    (
                        "Performance",
                        "Chunk visibility, simulation radius, FOV, framerate & animation controls",
                        SettingControl::SectionHeader("Minecraft Video", Icon::Shaders),
                    ),
                    (
                        "Render Distance",
                        "Visible chunk radius (6–8 chunks recommended on Mali-G52 with shaders)",
                        SettingControl::Slider {
                            value_label: &rd_str,
                            fraction: rd_frac,
                            minus_action: Action::RenderDistDelta(-2),
                            plus_action: Action::RenderDistDelta(2),
                        },
                    ),
                    (
                        "Simulation Distance",
                        "Active entity and block-tick radius around the player",
                        SettingControl::Slider {
                            value_label: &sd_str,
                            fraction: sd_frac,
                            minus_action: Action::SimDistDelta(-1),
                            plus_action: Action::SimDistDelta(1),
                        },
                    ),
                    (
                        "Field of View (FOV)",
                        "Horizontal camera view angle in degrees",
                        SettingControl::Slider {
                            value_label: &fov_str,
                            fraction: fov_frac,
                            minus_action: Action::FovDelta(-5.0),
                            plus_action: Action::FovDelta(5.0),
                        },
                    ),
                    (
                        "Graphics Quality Preset",
                        "Cycle between Fast, Fancy and Fabulous rendering modes",
                        SettingControl::Button(&preset_str, Action::CycleGraphicsPreset, false),
                    ),
                    (
                        "Max Framerate Ceiling",
                        "Cap gameplay FPS to save power or unlock for high-refresh displays",
                        SettingControl::Button(&fps_str, Action::CycleMaxFps, false),
                    ),
                    (
                        "Vertical Sync & Cloud Rendering",
                        "Tap switch to toggle VSync, or cycle Clouds in in-game video options",
                        SettingControl::Toggle(opts.vsync, Action::ToggleVsync),
                    ),
                    (
                        "Menu Background Blur",
                        "Cached zero-lag backdrop blur when opening inventory or pause menus",
                        SettingControl::Toggle(opts.menu_blur > 0, Action::ToggleMenuBlur),
                    ),
                    (
                        "Disable In-Game Animations",
                        "Turn off animated block textures, chunk fade, hand bobbing & UI transitions completely",
                        SettingControl::Toggle(game_anim_off, Action::ToggleGameAnimations),
                    ),
                ];
                let values = display_settings::values(&opts);
                rows.splice(5..5, display_settings::rows(&opts, &values));
                let max_scroll =
                    (settings_rows_height(&rows) + extra_ime - (list_bottom - list_top)).max(0.0);
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));
                draw_settings_rows(
                    ui,
                    &mut self.targets,
                    &mut self.list_targets,
                    content_x,
                    content_w,
                    list_top,
                    list_bottom,
                    list_top,
                    self.catalog.scroll,
                    &rows,
                );
                ui.set_clip(None);
            }
            SettingsCategory::Launcher => {
                let c = &self.catalog.config;
                let extra_ime = if ime_top_dp.is_some() { 180.0 } else { 0.0 };

                let theme_str = format!("{} ›", c.theme.preset.label());
                let ui_scale_str = format!("{} v", c.ui_scale_label());
                let input_str = format!("{} v", c.input_host.label());
                let worker_str = if c.worker_limit == 0 {
                    "Auto (Big.LITTLE Safe) v".to_owned()
                } else {
                    format!("{} threads v", c.worker_limit)
                };
                let cache_str = if c.cache_budget_mib == 0 {
                    "Default (80 MiB) v".to_owned()
                } else {
                    format!("{} MiB v", c.cache_budget_mib)
                };
                let server_str = if c.server.is_empty() {
                    "Singleplayer / Tap to set".to_owned()
                } else {
                    c.server.clone()
                };
                let game_anim_off = c.disable_game_animations || touch_cfg.disable_game_animations;

                let rows: [(&str, &str, SettingControl<'_>); 11] = [
                    (
                        "Appearance",
                        "Material 3 Expressive theme studio, adaptive phone DPI scaling & animation toggles",
                        SettingControl::SectionHeader(c.theme.preset.label(), Icon::Settings),
                    ),
                    (
                        "Launcher UI scale (Phone DPI)",
                        "Adapts launcher cards, text and buttons to your screen DPI",
                        SettingControl::Button(&ui_scale_str, Action::UiScale, false),
                    ),
                    (
                        "Disable Launcher Animations",
                        "Turn off page transitions, nav rail slides, shimmer & modal animations in launcher",
                        SettingControl::Toggle(
                            c.disable_launcher_animations,
                            Action::ToggleLauncherAnimations,
                        ),
                    ),
                    (
                        "Disable In-Game Animations",
                        "Turn off animated block textures, chunk fade, view bobbing & HUD animations in-game",
                        SettingControl::Toggle(game_anim_off, Action::ToggleGameAnimations),
                    ),
                    (
                        "Performance",
                        "CPU worker threads, RAM cache, input host & direct server launch",
                        SettingControl::SectionHeader("Engine", Icon::Folder),
                    ),
                    (
                        "Open directly in the game",
                        "Start in the selected instance. H > Launcher and the pause menu can still open the launcher",
                        SettingControl::Toggle(c.open_directly, Action::ToggleOpenDirectly),
                    ),
                    (
                        "Input host mode",
                        "Switch between touchscreen HUD and physical mouse/keyboard",
                        SettingControl::Button(&input_str, Action::InputHost, false),
                    ),
                    (
                        "Chunk worker thread ceiling",
                        "Background worldgen and chunk meshing worker limit",
                        SettingControl::Button(&worker_str, Action::WorkerLimit, false),
                    ),
                    (
                        "Reusable RAM cache budget",
                        "Pooled audio & mesh buffer cache ceiling",
                        SettingControl::Button(&cache_str, Action::CacheBudget, false),
                    ),
                    (
                        "Quick-join server address",
                        "Optional server IP:port to connect immediately on Play",
                        SettingControl::TextField {
                            label: "SERVER IP",
                            value: &c.server,
                            hint: &server_str,
                            active: self.catalog.editing == Some("server"),
                            action: Action::Field("server"),
                        },
                    ),
                    (
                        "Open game & world folders",
                        "Manage saves, resource packs and mods in Android Files",
                        SettingControl::Button("Open Files", Action::GameFiles, false),
                    ),
                ];

                let max_scroll =
                    (settings_rows_height(&rows) + extra_ime - (list_bottom - list_top)).max(0.0);
                if self.catalog.editing == Some("server")
                    && let Some(ime_y) = ime_top_dp
                {
                    let server_y = list_top + settings_row_top(&rows, 10) - self.catalog.scroll;
                    if server_y + SETTINGS_ROW_H > ime_y - 12.0 {
                        self.catalog.scroll =
                            (list_top + settings_row_top(&rows, 10) + SETTINGS_ROW_H
                                - (ime_y - 16.0))
                                .clamp(0.0, max_scroll);
                    }
                }
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));
                draw_settings_rows(
                    ui,
                    &mut self.targets,
                    &mut self.list_targets,
                    content_x,
                    content_w,
                    list_top,
                    list_bottom,
                    list_top,
                    self.catalog.scroll,
                    &rows,
                );
                ui.set_clip(None);
            }
            SettingsCategory::Theme => {
                use crate::ha_launcher::client::ui_theme::{
                    BackgroundMode, GradientDirection, THEME_ACCENT_SWATCHES,
                    THEME_BG_SWATCHES_DARK, THEME_BG_SWATCHES_LIGHT, ThemeAppearance, ThemePreset,
                    color,
                };
                let theme_cfg = self.catalog.config.theme.clone();
                let resolved = theme_cfg.resolve();
                let label_h = 34.0;
                let block_gap = 12.0;
                let prev_h = 96.0;
                let appearance_h = 38.0;
                let p_gap = 8.0;
                let p_h = 54.0;
                let p_cols = if compact { 2 } else { 4 };
                let p_rows = ThemePreset::ALL.len().div_ceil(p_cols);
                let presets_h = p_rows as f32 * (p_h + p_gap) - p_gap;
                let accent_y = label_h
                    + prev_h
                    + block_gap
                    + label_h
                    + appearance_h
                    + block_gap
                    + label_h
                    + presets_h
                    + block_gap
                    + label_h;
                let bg_y = accent_y + 50.0 + block_gap + label_h;
                let grad_stops_y = bg_y + 50.0 + block_gap + label_h + 36.0 + 8.0;
                let total_h = grad_stops_y + 50.0 + 8.0 + 38.0 + block_gap;
                let extra_ime = if ime_top_dp.is_some() { 200.0 } else { 0.0 };
                let max_scroll = (total_h + extra_ime - (list_bottom - list_top)).max(0.0);
                if let Some(ime_y) = ime_top_dp {
                    let target_row_y = match self.catalog.editing {
                        Some("theme_accent") => Some(list_top + accent_y),
                        Some("theme_bg" | "theme_surface") => Some(list_top + bg_y),
                        Some("theme_grad_start" | "theme_grad_mid" | "theme_grad_end") => {
                            Some(list_top + grad_stops_y)
                        }
                        _ => None,
                    };
                    if let Some(raw_y) = target_row_y {
                        let vis_y = raw_y - self.catalog.scroll;
                        if vis_y + 56.0 > ime_y - 12.0 {
                            self.catalog.scroll =
                                (raw_y + 56.0 - (ime_y - 16.0)).clamp(0.0, max_scroll);
                        }
                    }
                }
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));
                let mut cy = list_top - self.catalog.scroll;

                // 1. Live Interactive Theme Preview Card (with smooth pulse on change)
                settings_group_label(ui, content_x, cy, "Live preview");
                cy += label_h;
                let pulse = 0.985 + 0.015 * self.anim.theme_pulse;
                let pw = content_w * pulse;
                let px = content_x + (content_w - pw) * 0.5;
                if cy + prev_h >= list_top && cy <= list_bottom {
                    ui.rounded(px, cy, pw, prev_h, 20.0, my3_surface());
                    ui.clipped([px + 2.0, cy + 2.0, pw - 4.0, prev_h - 4.0], |ui| {
                        ui.draw_theme_background(
                            px + 2.0,
                            cy + 2.0,
                            pw - 4.0,
                            prev_h - 4.0,
                            &resolved,
                        );
                    });

                    // Mini surface card inside Live Preview
                    let inner_w = (pw - 28.0).max(160.0);
                    let inner_x = px + 14.0;
                    let inner_y = cy + 12.0;
                    ui.rounded(inner_x, inner_y, inner_w, 72.0, 12.0, resolved.surface);
                    ui.rounded(
                        inner_x + 12.0,
                        inner_y + 12.0,
                        42.0,
                        20.0,
                        6.0,
                        resolved.accent_soft,
                    );
                    ui.centered_fit(
                        Face::SemiBold,
                        9.5,
                        [inner_x + 12.0, inner_y + 12.0, 42.0, 20.0],
                        resolved.accent,
                        "LIVE",
                    );
                    let p_title = format!(
                        "{} • {} • {}",
                        theme_cfg.preset.label(),
                        if resolved.is_light { "Light" } else { "Dark" },
                        theme_cfg.background_mode.label()
                    );
                    let fit_pt =
                        ui.fit_text(Face::SemiBold, 13.5, &p_title, (inner_w - 190.0).max(80.0));
                    ui.text(
                        Face::SemiBold,
                        13.5,
                        inner_x + 62.0,
                        inner_y + 11.0,
                        resolved.text_primary,
                        &fit_pt,
                    );
                    let p_sub = format!(
                        "Accent {}  •  Background {}",
                        theme_cfg.custom_accent_hex,
                        if resolved.is_gradient {
                            format!(
                                "{} → {}",
                                theme_cfg.gradient_start_hex, theme_cfg.gradient_end_hex
                            )
                        } else {
                            theme_cfg.custom_bg_hex.clone()
                        }
                    );
                    let fit_ps =
                        ui.fit_text(Face::Regular, 11.0, &p_sub, (inner_w - 190.0).max(80.0));
                    ui.text(
                        Face::Regular,
                        11.0,
                        inner_x + 12.0,
                        inner_y + 42.0,
                        resolved.text_muted,
                        &fit_ps,
                    );

                    // Reset to Default button inside Live Preview card
                    let reset_r = [inner_x + inner_w - 118.0, inner_y + 18.0, 106.0, 36.0];
                    button(
                        ui,
                        &mut self.targets,
                        reset_r,
                        "Reset Default",
                        Action::ResetTheme,
                        false,
                    );
                    self.list_targets.push((reset_r, Action::ResetTheme));
                }
                cy += prev_h + block_gap;

                // 2. Appearance Mode (Dark Mode vs Light Mode) & Background Mode (Solid vs Gradient)
                settings_group_label(ui, content_x, cy, "Appearance");
                cy += label_h;
                if cy + appearance_h >= list_top && cy <= list_bottom {
                    let half = (content_w - 10.0) * 0.5;
                    let quarter = (half - 6.0) * 0.5;
                    for (i, (lbl, mode, active)) in [
                        ("Dark", ThemeAppearance::Dark, !resolved.is_light),
                        ("Light", ThemeAppearance::Light, resolved.is_light),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let r = [content_x + i as f32 * (quarter + 6.0), cy, quarter, 38.0];
                        button(
                            ui,
                            &mut self.targets,
                            r,
                            lbl,
                            Action::SetThemeAppearance(mode),
                            active,
                        );
                        self.list_targets
                            .push((r, Action::SetThemeAppearance(mode)));
                    }
                    for (i, (lbl, bmode, active)) in [
                        (
                            "Solid BG",
                            BackgroundMode::Solid,
                            theme_cfg.background_mode == BackgroundMode::Solid,
                        ),
                        (
                            "Gradient BG",
                            BackgroundMode::Gradient,
                            theme_cfg.background_mode == BackgroundMode::Gradient,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let r = [
                            content_x + half + 10.0 + i as f32 * (quarter + 6.0),
                            cy,
                            quarter,
                            38.0,
                        ];
                        button(
                            ui,
                            &mut self.targets,
                            r,
                            lbl,
                            Action::SetThemeBackgroundMode(bmode),
                            active,
                        );
                        self.list_targets
                            .push((r, Action::SetThemeBackgroundMode(bmode)));
                    }
                }
                cy += appearance_h + block_gap;

                // 3. Preset Themes Grid (8 Presets: 2 rows x 4 columns on wide, or 4 rows x 2 columns on compact)
                settings_group_label(ui, content_x, cy, "Theme presets");
                cy += label_h;
                let p_w = (content_w - p_gap * (p_cols as f32 - 1.0)) / p_cols as f32;
                for (idx, preset) in ThemePreset::ALL.into_iter().enumerate() {
                    let col = idx % p_cols;
                    let row = idx / p_cols;
                    let rx = content_x + col as f32 * (p_w + p_gap);
                    let ry = cy + row as f32 * (p_h + p_gap);
                    let r = [rx, ry, p_w, p_h];
                    let active = theme_cfg.preset == preset;
                    self.list_targets
                        .push((r, Action::SelectThemePreset(preset)));
                    if ry + p_h >= list_top && ry <= list_bottom {
                        ui.rounded(
                            rx,
                            ry,
                            p_w,
                            p_h,
                            16.0,
                            if active {
                                my3_nav_active()
                            } else {
                                my3_card_bg()
                            },
                        );
                        let (p_bg, _, p_acc, _, _, _, _) = preset.palette_rgb();
                        ui.rounded(rx + 10.0, ry + 11.0, 16.0, 16.0, 8.0, color::hex(p_bg, 255));
                        ui.stroke_rounded(
                            rx + 10.0,
                            ry + 11.0,
                            16.0,
                            16.0,
                            8.0,
                            1.2,
                            color::hex(p_acc, 255),
                        );
                        ui.rounded(
                            rx + 20.0,
                            ry + 15.0,
                            12.0,
                            12.0,
                            6.0,
                            color::hex(p_acc, 255),
                        );
                        let fit_lbl = ui.fit_text(Face::SemiBold, 11.8, preset.label(), p_w - 42.0);
                        ui.text(
                            Face::SemiBold,
                            11.8,
                            rx + 36.0,
                            ry + 8.0,
                            my3_text(),
                            &fit_lbl,
                        );
                        let fit_sub =
                            ui.fit_text(Face::Regular, 9.5, preset.subtitle(), p_w - 20.0);
                        ui.text(
                            Face::Regular,
                            9.5,
                            rx + 10.0,
                            ry + 31.0,
                            my3_muted(),
                            &fit_sub,
                        );
                        if let Some(c) = ui.clip_rect(r) {
                            self.targets.push((c, Action::SelectThemePreset(preset)));
                        }
                    }
                }
                cy += presets_h + block_gap;

                // 4. Custom Accent Color Swatches + Hex Input
                settings_group_label(ui, content_x, cy, "Accent color");
                cy += label_h;
                if cy + 52.0 >= list_top && cy <= list_bottom {
                    ui.rounded(content_x, cy, content_w, 50.0, 16.0, my3_surface());
                    let sw_size = 30.0;
                    let sw_gap = 8.0;
                    for (i, (rgb, hex_str, _name)) in THEME_ACCENT_SWATCHES.into_iter().enumerate()
                    {
                        let sx = content_x + 12.0 + i as f32 * (sw_size + sw_gap);
                        if sx + sw_size > content_x + content_w - 134.0 {
                            break;
                        }
                        let sr = [sx, cy + 10.0, sw_size, sw_size];
                        let is_sel = theme_cfg.custom_accent_hex.eq_ignore_ascii_case(hex_str);
                        ui.rounded(sr[0], sr[1], sr[2], sr[3], 15.0, color::hex(rgb, 255));
                        if is_sel {
                            ui.stroke_rounded(
                                sr[0] - 2.0,
                                sr[1] - 2.0,
                                sr[2] + 4.0,
                                sr[3] + 4.0,
                                17.0,
                                2.0,
                                my3_text(),
                            );
                        }
                        if let Some(c) = ui.clip_rect(sr) {
                            self.targets.push((c, Action::SelectAccentSwatch(rgb)));
                            self.list_targets.push((c, Action::SelectAccentSwatch(rgb)));
                        }
                    }
                    let hex_btn_r = ui.text_field(
                        content_x + content_w - 126.0,
                        cy + 5.0,
                        114.0,
                        40.0,
                        "ACCENT HEX",
                        &theme_cfg.custom_accent_hex,
                        "#9A7BFF",
                        self.catalog.editing == Some("theme_accent"),
                    );
                    if let Some(c) = ui.clip_rect(hex_btn_r) {
                        self.targets.push((c, Action::Field("theme_accent")));
                    }
                    self.list_targets
                        .push((hex_btn_r, Action::Field("theme_accent")));
                }
                cy += 50.0 + block_gap;

                // 5. Custom Background & Surface Colors
                settings_group_label(ui, content_x, cy, "Background & surface");
                cy += label_h;
                if cy + 52.0 >= list_top && cy <= list_bottom {
                    ui.rounded(content_x, cy, content_w, 50.0, 16.0, my3_surface());
                    let bg_swatches = if resolved.is_light {
                        THEME_BG_SWATCHES_LIGHT
                    } else {
                        THEME_BG_SWATCHES_DARK
                    };
                    let sw_size = 30.0;
                    let sw_gap = 8.0;
                    for (i, (rgb, hex_str, _name)) in bg_swatches.into_iter().enumerate() {
                        let sx = content_x + 12.0 + i as f32 * (sw_size + sw_gap);
                        if sx + sw_size > content_x + content_w - 238.0 {
                            break;
                        }
                        let sr = [sx, cy + 10.0, sw_size, sw_size];
                        let is_sel = theme_cfg.custom_bg_hex.eq_ignore_ascii_case(hex_str);
                        ui.rounded(sr[0], sr[1], sr[2], sr[3], 15.0, color::hex(rgb, 255));
                        ui.stroke_rounded(
                            sr[0],
                            sr[1],
                            sr[2],
                            sr[3],
                            15.0,
                            if is_sel { 2.0 } else { 1.0 },
                            if is_sel { my3_accent() } else { my3_border() },
                        );
                        if let Some(c) = ui.clip_rect(sr) {
                            self.targets.push((c, Action::SelectBgSwatch(rgb)));
                            self.list_targets.push((c, Action::SelectBgSwatch(rgb)));
                        }
                    }
                    let bg_hex_r = ui.text_field(
                        content_x + content_w - 232.0,
                        cy + 5.0,
                        108.0,
                        40.0,
                        "BG HEX",
                        &theme_cfg.custom_bg_hex,
                        "#13111C",
                        self.catalog.editing == Some("theme_bg"),
                    );
                    if let Some(c) = ui.clip_rect(bg_hex_r) {
                        self.targets.push((c, Action::Field("theme_bg")));
                    }
                    self.list_targets
                        .push((bg_hex_r, Action::Field("theme_bg")));

                    let surf_hex_r = ui.text_field(
                        content_x + content_w - 118.0,
                        cy + 5.0,
                        108.0,
                        40.0,
                        "CARD HEX",
                        &theme_cfg.custom_surface_hex,
                        "#1D192B",
                        self.catalog.editing == Some("theme_surface"),
                    );
                    if let Some(c) = ui.clip_rect(surf_hex_r) {
                        self.targets.push((c, Action::Field("theme_surface")));
                    }
                    self.list_targets
                        .push((surf_hex_r, Action::Field("theme_surface")));
                }
                cy += 50.0 + block_gap;

                // 6. Custom Gradient Direction & Color Stops
                settings_group_label(ui, content_x, cy, "Gradient");
                cy += label_h;
                if cy + 44.0 >= list_top && cy <= list_bottom {
                    let dir_w = (content_w - 18.0) * 0.25;
                    for (i, dir) in GradientDirection::ALL.into_iter().enumerate() {
                        let r = [content_x + i as f32 * (dir_w + 6.0), cy, dir_w, 36.0];
                        button(
                            ui,
                            &mut self.targets,
                            r,
                            dir.label(),
                            Action::SetGradientDirection(dir),
                            theme_cfg.gradient_direction == dir,
                        );
                        self.list_targets
                            .push((r, Action::SetGradientDirection(dir)));
                    }
                }
                cy += 36.0 + 8.0;

                if cy + 54.0 >= list_top && cy <= list_bottom {
                    ui.rounded(content_x, cy, content_w, 50.0, 16.0, my3_surface());
                    let stop_w = ((content_w - 36.0) / 3.0).max(80.0);
                    for (i, (lbl, hex_val, field_name)) in [
                        (
                            "Stop 1",
                            theme_cfg.gradient_start_hex.as_str(),
                            "theme_grad_start",
                        ),
                        (
                            if theme_cfg.use_three_stops {
                                "Mid Stop"
                            } else {
                                "Mid (Off)"
                            },
                            theme_cfg.gradient_mid_hex.as_str(),
                            "theme_grad_mid",
                        ),
                        (
                            "End Stop",
                            theme_cfg.gradient_end_hex.as_str(),
                            "theme_grad_end",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let r = ui.text_field(
                            content_x + 8.0 + i as f32 * (stop_w + 8.0),
                            cy + 5.0,
                            stop_w,
                            40.0,
                            lbl,
                            hex_val,
                            "#1A1333",
                            self.catalog.editing == Some(field_name),
                        );
                        if let Some(c) = ui.clip_rect(r) {
                            self.targets.push((c, Action::Field(field_name)));
                        }
                        self.list_targets.push((r, Action::Field(field_name)));
                    }
                }
                cy += 50.0 + 8.0;

                if cy + 44.0 >= list_top && cy <= list_bottom {
                    let half = (content_w - 8.0) * 0.5;
                    let three_r = [content_x, cy, half, 38.0];
                    button(
                        ui,
                        &mut self.targets,
                        three_r,
                        if theme_cfg.use_three_stops {
                            "3-Stop Gradient: Enabled"
                        } else {
                            "2-Stop Gradient (Tap for 3)"
                        },
                        Action::ToggleGradientThreeStops,
                        theme_cfg.use_three_stops,
                    );
                    self.list_targets
                        .push((three_r, Action::ToggleGradientThreeStops));

                    let mid_lbl = format!(
                        "Mid Stop Position: {:.0}%",
                        theme_cfg.gradient_mid_pos * 100.0
                    );
                    let mid_r = [content_x + half + 8.0, cy, half, 38.0];
                    button(
                        ui,
                        &mut self.targets,
                        mid_r,
                        &mid_lbl,
                        Action::StepGradientMidPos(1),
                        false,
                    );
                    self.list_targets
                        .push((mid_r, Action::StepGradientMidPos(1)));
                }

                ui.set_clip(None);
            }
            SettingsCategory::Controls => {
                let style = touch_cfg.control_style;
                let is_mcpe = style == crate::ha_launcher::client::touch::ControlStyle::Mcpe;
                let is_goy = style == crate::ha_launcher::client::touch::ControlStyle::GoyControl;
                let sys_name = style.label();
                let sys_presets =
                    crate::ha_launcher::client::touch::Settings::list_presets(&game_home, style);
                let preset_label = format!(
                    "{} ({} presets) v",
                    touch_cfg.preset_name,
                    sys_presets.len()
                );
                let preset_sub = format!(
                    "{}  •  controls/{}/{}.json{}",
                    touch_cfg.preset_description,
                    style.storage_subdir(),
                    touch_cfg.preset_id,
                    if touch_cfg.is_default_preset() {
                        " (Protected Default)"
                    } else {
                        ""
                    }
                );
                let editor_title = format!("{} Control Editor", sys_name);
                let editor_sub = match style {
                    crate::ha_launcher::client::touch::ControlStyle::Mcpe => {
                        "Customize MCPE controls with exact Minecraft sprites, size, opacity & alignment"
                    }
                    crate::ha_launcher::client::touch::ControlStyle::GoyControl => {
                        "Customize GoyControl buttons, custom keys, toggle, swipe & pass-through"
                    }
                };
                let preset_row_title = format!("{} Preset Selector", sys_name);
                let copy_title = format!("Copy {} Preset ('{}')", sys_name, touch_cfg.preset_name);
                let copy_btn_label = if self.catalog.editing == Some("profile_name")
                    && self.catalog.config.preset_edit_mode == "copy"
                {
                    "Typing Name..."
                } else if self.catalog.editing == Some("profile_desc")
                    && self.catalog.config.preset_edit_mode == "copy"
                {
                    "Typing Desc..."
                } else {
                    "Copy Preset"
                };
                let edit_meta_title = format!("Edit {} Preset Name & Description", sys_name);
                let edit_meta_sub = if touch_cfg.is_default_preset() {
                    "Default layout is protected and cannot be renamed or overwritten; use Copy Preset"
                } else {
                    "Pencil / Edit: rename or update description of the selected user preset"
                };
                let edit_meta_btn = if touch_cfg.is_default_preset() {
                    "Protected"
                } else if self.catalog.editing == Some("profile_name")
                    && self.catalog.config.preset_edit_mode == "edit"
                {
                    "Typing Name..."
                } else if self.catalog.editing == Some("profile_desc")
                    && self.catalog.config.preset_edit_mode == "edit"
                {
                    "Typing Desc..."
                } else {
                    "Edit (Pencil)"
                };

                let mouse_sens = format!("{:.0}%", opts.sensitivity * 200.0);
                let touch_sens = format!("{:.0}%", touch_cfg.sensitivity * 100.0);
                let btn_scale = format!("{:.0}%", touch_cfg.button_scale * 100.0);
                let ptr_size = format!("{:.0}%", touch_cfg.virtual_mouse_pointer_scale * 100.0);
                let gyro_sens = format!("{:.0}%", touch_cfg.gyro_sensitivity * 100.0);
                let touch_sens_frac = ((touch_cfg.sensitivity - 0.20) / 2.30).clamp(0.0, 1.0);
                let btn_scale_frac = ((touch_cfg.button_scale - 0.50) / 1.50).clamp(0.0, 1.0);
                let ptr_size_frac =
                    ((touch_cfg.virtual_mouse_pointer_scale - 0.50) / 1.50).clamp(0.0, 1.0);
                let gyro_sens_frac = ((touch_cfg.gyro_sensitivity - 0.20) / 2.80).clamp(0.0, 1.0);
                let mouse_sens_frac = opts.sensitivity.clamp(0.0, 1.0);
                let scheme_str = touch_cfg.mode.label();
                let zone_str = touch_cfg.joystick_style.move_area.label();
                let invert_y_active = opts.invert_y || touch_cfg.invert_y;
                let sprint_latch_active = opts.toggle_sprint || touch_cfg.sprint_toggle;

                let rows: [(&str, &str, SettingControl<'_>); 27] = [
                    (
                        "Layout",
                        "Visual HUD canvas editor, multi-profile switcher, duplication & JSON export",
                        SettingControl::SectionHeader(sys_name, Icon::MenuEquals),
                    ),
                    (
                        &editor_title,
                        editor_sub,
                        SettingControl::Button(
                            "Customize Controls",
                            Action::OpenControlEditor,
                            true,
                        ),
                    ),
                    (
                        &preset_row_title,
                        &preset_sub,
                        SettingControl::Button(&preset_label, Action::ControlProfileChooser, false),
                    ),
                    (
                        &copy_title,
                        "Duplicate selected layout into a new independent preset with custom name & description",
                        if self.catalog.editing == Some("profile_name") {
                            SettingControl::TextField {
                                label: "PRESET NAME",
                                value: &self.catalog.config.custom_profile_name,
                                hint: "Enter preset name",
                                active: true,
                                action: Action::Field("profile_name"),
                            }
                        } else {
                            SettingControl::Button(copy_btn_label, Action::CopyActivePreset, false)
                        },
                    ),
                    (
                        &edit_meta_title,
                        edit_meta_sub,
                        if self.catalog.editing == Some("profile_desc") {
                            SettingControl::TextField {
                                label: "DESCRIPTION",
                                value: &self.catalog.config.custom_profile_desc,
                                hint: "Enter preset description",
                                active: true,
                                action: Action::Field("profile_desc"),
                            }
                        } else {
                            SettingControl::Button(
                                edit_meta_btn,
                                Action::EditActivePresetMeta,
                                false,
                            )
                        },
                    ),
                    (
                        "Export Active Control Preset",
                        "Export current layout JSON to Horizon Reports & controls folder",
                        SettingControl::Button("Export JSON", Action::ExportControlProfile, false),
                    ),
                    (
                        "Camera",
                        "Touch swipe responsiveness, 3D look multiplier, Y-axis inversion & crosshair mode",
                        SettingControl::SectionHeader("CAMERA", Icon::Shaders),
                    ),
                    (
                        "Sensitivity (Touch Look Speed)",
                        "Direct finger drag camera rotation speed multiplier",
                        SettingControl::Slider {
                            value_label: &touch_sens,
                            fraction: touch_sens_frac,
                            minus_action: Action::TouchSensDelta(-0.10),
                            plus_action: Action::TouchSensDelta(0.10),
                        },
                    ),
                    (
                        "3D Camera Base Sensitivity",
                        "Base in-game 3D look sensitivity stored in options.txt",
                        SettingControl::Slider {
                            value_label: &mouse_sens,
                            fraction: mouse_sens_frac,
                            minus_action: Action::MouseSensDelta(-0.05),
                            plus_action: Action::MouseSensDelta(0.05),
                        },
                    ),
                    (
                        "Invert Y-Axis",
                        "Inverts vertical camera look direction for touch and mouse",
                        SettingControl::Toggle(invert_y_active, Action::ToggleInvertY),
                    ),
                    (
                        "Split Touch (Aim & Look)",
                        "Separates aiming and camera look with center crosshair",
                        SettingControl::Toggle(touch_cfg.crosshair(), Action::ToggleSplitControls),
                    ),
                    (
                        "Ergonomics",
                        "On-screen button scale, thumbstick vs D-Pad, active touch zone & haptics",
                        SettingControl::SectionHeader("ERGONOMICS", Icon::Settings),
                    ),
                    (
                        "HUD Button Scale",
                        "Global size multiplier for on-screen touch buttons",
                        SettingControl::Slider {
                            value_label: &btn_scale,
                            fraction: btn_scale_frac,
                            minus_action: Action::ButtonScaleDelta(-0.10),
                            plus_action: Action::ButtonScaleDelta(0.10),
                        },
                    ),
                    (
                        "Movement Control Scheme",
                        "Switch between classic D-Pad buttons and analog thumb joystick",
                        SettingControl::Button(scheme_str, Action::ToggleControlScheme, false),
                    ),
                    (
                        "Joystick Active Touch Zone",
                        "Choose Follow Finger, Mid-Bottom Left, Right Side, or Fixed origin",
                        SettingControl::Button(zone_str, Action::CycleJoystickZone, false),
                    ),
                    (
                        "Left-Handed HUD Mirroring",
                        "Mirrors movement controls to the right side of the screen",
                        SettingControl::Toggle(touch_cfg.left_handed, Action::ToggleLeftHanded),
                    ),
                    (
                        "Toggle Sprint Mode",
                        "Latch sprint on a single tap instead of holding the sprint button",
                        SettingControl::Toggle(sprint_latch_active, Action::ToggleSprintLatch),
                    ),
                    (
                        "Inventory Walk Controls",
                        "Keep movement controls active while inventory or chest screens are open",
                        SettingControl::Toggle(
                            touch_cfg.inventory_controls,
                            Action::ToggleInventoryControls,
                        ),
                    ),
                    (
                        "Auto-Jump",
                        "Automatically jump when walking up 1-block terrain steps",
                        SettingControl::Toggle(opts.auto_jump, Action::ToggleAutoJump),
                    ),
                    (
                        "Control Hub Button",
                        "Show the top-left control menu button",
                        SettingControl::Toggle(
                            touch_cfg.show_control_hub,
                            Action::ToggleControlHub,
                        ),
                    ),
                    (
                        "UI Vibration",
                        "Vibration when pressing interface buttons",
                        SettingControl::Toggle(touch_cfg.ui_vibrate, Action::ToggleTouchUiVibrate),
                    ),
                    (
                        "Gameplay Vibration",
                        "Vibration for damage and block breaking",
                        SettingControl::Toggle(touch_cfg.vibrate, Action::ToggleTouchVibrate),
                    ),
                    (
                        "Pointer & gyro",
                        "Windows 11 menu cursor scaling and motion-assisted gyroscope aiming",
                        SettingControl::SectionHeader("POINTER & GYRO", Icon::Play),
                    ),
                    (
                        "Authoritative Virtual Mouse",
                        "Enable virtual mouse pointer in menus and on-demand in GoyControl",
                        SettingControl::Toggle(
                            touch_cfg.virtual_mouse_enabled,
                            Action::ToggleVirtualMouseEnabled,
                        ),
                    ),
                    (
                        "Virtual Cursor Scale",
                        "Adjust size of the Windows 11 virtual mouse arrow in menus",
                        SettingControl::Slider {
                            value_label: &ptr_size,
                            fraction: ptr_size_frac,
                            minus_action: Action::PointerSizeDelta(-0.10),
                            plus_action: Action::PointerSizeDelta(0.10),
                        },
                    ),
                    (
                        "Gyroscope Aiming",
                        "Tilt your phone for fine bow and crosshair aiming adjustments",
                        SettingControl::Toggle(touch_cfg.gyroscope, Action::ToggleGyro),
                    ),
                    (
                        "Gyroscope Sensitivity",
                        "Fine-tune motion tilt speed when Gyroscope Aiming is enabled",
                        SettingControl::Slider {
                            value_label: &gyro_sens,
                            fraction: gyro_sens_frac,
                            minus_action: Action::GyroSensDelta(-0.10),
                            plus_action: Action::GyroSensDelta(0.10),
                        },
                    ),
                ];

                let max_scroll =
                    (74.0 + settings_rows_height(&rows) - (list_bottom - list_top)).max(0.0);
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));

                // M3 Expressive Control Engine Hero Selector Cards
                let picker_y = list_top - self.catalog.scroll;
                if picker_y + 66.0 >= list_top && picker_y <= list_bottom {
                    let half_w = (content_w - 10.0) * 0.5;
                    for (i, (title, sub, badge, selected, action)) in [
                        (
                            "MCPE (Default)",
                            "Vanilla touch sprites, D-Pad & thumbstick",
                            "CLASSIC HUD",
                            is_mcpe,
                            Action::SelectControlMode(
                                crate::ha_launcher::client::touch::ControlStyle::Mcpe,
                            ),
                        ),
                        (
                            "GoyControl",
                            "Custom multi-bind HUD, macros & pass-through",
                            "PRO OVERLAY",
                            is_goy,
                            Action::SelectControlMode(
                                crate::ha_launcher::client::touch::ControlStyle::GoyControl,
                            ),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let rx = content_x + i as f32 * (half_w + 10.0);
                        let rect = [rx, picker_y, half_w, 66.0];
                        if let Some(c) = ui.clip_rect(rect) {
                            self.targets.push((c, action));
                        }
                        self.list_targets.push((rect, action));
                        ui.rounded(
                            rx,
                            picker_y,
                            half_w,
                            66.0,
                            20.0,
                            if selected {
                                my3_nav_active()
                            } else {
                                my3_card_bg()
                            },
                        );
                        let rad_x = rx + 16.0;
                        let rad_y = picker_y + 23.0;
                        ui.stroke_rounded(
                            rad_x,
                            rad_y,
                            20.0,
                            20.0,
                            10.0,
                            1.8,
                            if selected { my3_accent() } else { my3_muted() },
                        );
                        if selected {
                            ui.rounded(rad_x + 5.0, rad_y + 5.0, 10.0, 10.0, 5.0, my3_accent());
                        }
                        let chip_w = 78.0;
                        let chip_x = rx + half_w - chip_w - 10.0;
                        ui.rounded(
                            chip_x,
                            picker_y + 10.0,
                            chip_w,
                            20.0,
                            10.0,
                            if selected {
                                my3_accent_soft()
                            } else {
                                my3_surface_high()
                            },
                        );
                        ui.centered_fit(
                            Face::SemiBold,
                            8.5,
                            [chip_x + 4.0, picker_y + 10.0, chip_w - 8.0, 20.0],
                            if selected { my3_accent() } else { my3_muted() },
                            if selected { "ACTIVE" } else { badge },
                        );
                        let text_x = rx + 44.0;
                        let max_w = (half_w - 134.0).max(56.0);
                        let fitted = ui.fit_text(Face::SemiBold, 14.5, title, max_w);
                        ui.text(
                            Face::SemiBold,
                            14.5,
                            text_x,
                            picker_y + 11.0,
                            my3_text(),
                            &fitted,
                        );
                        let sub_max_w = (half_w - 54.0).max(60.0);
                        let fitted_sub = ui.fit_text(Face::Regular, 11.5, sub, sub_max_w);
                        ui.text(
                            Face::Regular,
                            11.5,
                            text_x,
                            picker_y + 36.0,
                            my3_muted(),
                            &fitted_sub,
                        );
                    }
                }

                draw_settings_rows(
                    ui,
                    &mut self.targets,
                    &mut self.list_targets,
                    content_x,
                    content_w,
                    list_top,
                    list_bottom,
                    list_top + 74.0,
                    self.catalog.scroll,
                    &rows,
                );
                ui.set_clip(None);
            }
            SettingsCategory::Experimental => {
                let c = &self.catalog.config;

                let rows: [(&str, &str, SettingControl<'_>); 10] = [
                    (
                        "Performance",
                        "Hardware-tuned presets for Mali-G52 / Adreno GPUs and high-refresh displays",
                        SettingControl::SectionHeader("Performance modes", Icon::Flask),
                    ),
                    (
                        "Super Performance Mode",
                        "Aggressive chunk culling, fast clouds, minimal particles & Vulkan batching",
                        SettingControl::Toggle(c.super_perf_mode, Action::ToggleSuperPerf),
                    ),
                    (
                        "Battery Performance Mode",
                        "Caps framerate to 60 FPS with VSync and reduces background worker wakeups",
                        SettingControl::Toggle(c.battery_perf_mode, Action::ToggleBatteryPerf),
                    ),
                    (
                        "Max FPS Mode (Uncapped 260 FPS)",
                        "Disables VSync, unlocks framerate ceiling and requests maximum display Hz",
                        SettingControl::Toggle(c.max_fps_mode, Action::ToggleMaxFpsMode),
                    ),
                    (
                        "Engine tuning",
                        "Direct touch dispatch, 4 MiB chunk upload budget boost & Android ADPF thermal hints",
                        SettingControl::SectionHeader("Engine tuning", Icon::Gear),
                    ),
                    (
                        "Zero-Latency Touch Pipeline",
                        "Bypasses redundant pointer filtering for instant camera & virtual mouse response",
                        SettingControl::Toggle(
                            c.zero_latency_touch,
                            Action::ToggleZeroLatencyTouch,
                        ),
                    ),
                    (
                        "Fast Chunk Mesh Upload Boost",
                        "Increases per-frame GPU upload budget to 4 MiB to eliminate movement stutter",
                        SettingControl::Toggle(c.fast_chunk_upload, Action::ToggleFastChunkUpload),
                    ),
                    (
                        "Android ADPF Performance Hints",
                        "Sends real-time CPU thermal & frame-work hints to the Android scheduler",
                        SettingControl::Toggle(
                            c.device.performance_hints,
                            Action::PerformanceHints,
                        ),
                    ),
                    (
                        "Detailed GPU Pass Profiling",
                        "Records per-pass GPU timings in diagnostic reports (adds minor overhead)",
                        SettingControl::Toggle(c.device.gpu_profile, Action::GpuProfile),
                    ),
                    (
                        "Experimental Leaf Culling",
                        "Simplifies dense foliage and changes its appearance; applies on next Play",
                        SettingControl::Toggle(
                            c.experimental_leaf_culling,
                            Action::ToggleExperimentalLeaves,
                        ),
                    ),
                ];

                let max_scroll = (settings_rows_height(&rows) - (list_bottom - list_top)).max(0.0);
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));
                draw_settings_rows(
                    ui,
                    &mut self.targets,
                    &mut self.list_targets,
                    content_x,
                    content_w,
                    list_top,
                    list_bottom,
                    list_top,
                    self.catalog.scroll,
                    &rows,
                );
                ui.set_clip(None);
            }
            SettingsCategory::Diagnostics => {
                let c = &self.catalog.config;

                let rows: [(&str, &str, SettingControl<'_>); 7] = [
                    (
                        "Runtime health",
                        "Live engine summary, shader/Vulkan health check, crash logs & ZIP bundle export",
                        SettingControl::SectionHeader("Runtime health", Icon::Terminal),
                    ),
                    (
                        "Inspect logs & device summary",
                        "Open interactive Diagnostics & Runtime Health Summary dialog",
                        SettingControl::Button("View Summary", Action::Logs, true),
                    ),
                    (
                        "Export diagnostic report (.zip)",
                        "Packages logs and device info into a local ZIP for troubleshooting",
                        SettingControl::Button("Export ZIP", Action::ExportDiagnostics, false),
                    ),
                    (
                        "Telemetry & saves",
                        "JSONL frame-time recorder and direct access to world saves",
                        SettingControl::SectionHeader("Telemetry & saves", Icon::Folder),
                    ),
                    (
                        "Record gameplay performance",
                        "Captures frame-time and chunk-build telemetry during Play (up to 30 min)",
                        SettingControl::Toggle(c.record_performance, Action::RecordPerformance),
                    ),
                    (
                        "Export raw performance data (.jsonl)",
                        "Share or inspect recorded frame telemetry in Android Files",
                        SettingControl::Button("Export JSONL", Action::ExportPerformance, false),
                    ),
                    (
                        "World backup & file manager",
                        "Open worlds folder in system Files to back up or copy saves",
                        SettingControl::Button("World Files", Action::WorldFiles, false),
                    ),
                ];

                let max_scroll = (settings_rows_height(&rows) - (list_bottom - list_top)).max(0.0);
                self.catalog.scroll = self.catalog.scroll.clamp(0.0, max_scroll);
                self.list_view = Some([list_top, list_bottom, max_scroll]);

                ui.set_clip(Some([
                    content_x - 2.0,
                    list_top,
                    content_w + 4.0,
                    (list_bottom - list_top).max(1.0),
                ]));
                draw_settings_rows(
                    ui,
                    &mut self.targets,
                    &mut self.list_targets,
                    content_x,
                    content_w,
                    list_top,
                    list_bottom,
                    list_top,
                    self.catalog.scroll,
                    &rows,
                );
                ui.set_clip(None);
            }
            // Not reachable from the category grid yet.
            SettingsCategory::Overview => {}
        }
    }

    pub(super) fn activate(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let (Some(r), Some(gui)) = (&self.renderer, &self.gui) else {
            return Ok(());
        };
        let mut b = HudBatch::scratch([r.config.width, r.config.height]);
        let mut ui = Ui::mobile(&gui.atlas, &mut b, (0.0, 0.0));
        ui.avoid_cutout(safe_insets_px());
        let p = self.focus.and_then(|index| self.targets.get(index)).map_or(
            [
                self.cursor.0 as f32 / ui.density - ui.ox,
                self.cursor.1 as f32 / ui.density - ui.oy,
            ],
            |([x, y, w, h], _)| [x + w / 2.0, y + h / 2.0],
        );
        let action = self
            .targets
            .iter()
            .rev()
            .find(|([x, y, w, h], _)| {
                (*x..*x + *w).contains(&p[0]) && (*y..*y + *h).contains(&p[1])
            })
            .map(|(_, a)| a.clone());
        if crate::ha_launcher::documents::busy() {
            return Ok(());
        }
        if self.catalog.busy()
            && !matches!(
                action,
                Some(
                    Action::PauseCatalogDownload
                        | Action::CancelCatalogDownload
                        | Action::Page(_)
                        | Action::Account
                )
            )
        {
            return Ok(());
        }
        self.focus = None;
        if action.is_some() && crate::ha_launcher::client::official_install::ready(&self.home) {
            let audio = self.audio.get_or_insert_with(|| {
                let mut audio = crate::ha_launcher::client::audio::Audio::new(
                    &crate::ha_launcher::client::resource_source::ResourceSource::directory(
                        crate::ha_launcher::client::logging::private_home().join("resources"),
                    ),
                );
                let settings = crate::ha_launcher::client::settings::Settings::load(
                    &self
                        .catalog
                        .config
                        .game_home(&self.home)
                        .join("options.txt"),
                );
                audio.master = settings.volumes[0];
                let mut volumes = settings.volumes;
                volumes[0] = 1.0;
                crate::ha_launcher::client::settings::set_source_volumes(volumes);
                audio
            });
            audio.play_button_click();
        }
        match action {
            Some(Action::PauseInstall) => {
                let next = !self.install_paused.load(Ordering::Relaxed);
                self.install_paused.store(next, Ordering::Relaxed);
            }
            Some(Action::CancelInstall) => {
                self.install_cancelled.store(true, Ordering::Relaxed);
                self.install_paused.store(false, Ordering::Relaxed);
                self.worker = None;
                self.catalog.status = "Game preparation cancelled.".into();
            }
            Some(Action::PauseCatalogDownload) => {
                self.catalog.toggle_pause();
            }
            Some(Action::CancelCatalogDownload) => {
                self.catalog.cancel_download();
            }
            Some(Action::ConfirmExit) => {
                events.exit();
            }
            Some(Action::SettingsCat(cat)) => {
                self.catalog.settings_category = cat;
                self.catalog.scroll = 0.0;
                self.anim.trigger_page_transition();
            }
            Some(Action::OpenProject(index)) => {
                if let Some(project) = self.catalog.results.get(index).cloned() {
                    self.catalog
                        .open_project_modal(&self.home, project, None, Some(index));
                }
            }
            Some(Action::OpenBundledProject(id)) => {
                if let Some((_, title, desc)) =
                    crate::ha_launcher::client::mod_list::ANDROID_BUNDLED
                        .iter()
                        .find(|(bid, _, _)| *bid == id)
                {
                    let project = crate::ha_launcher::browser::Project {
                        source: crate::ha_launcher::browser::SourceId::Horizon,
                        id: (*id).to_owned(),
                        slug: (*id).to_owned(),
                        title: (*title).to_owned(),
                        summary: (*desc).to_owned(),
                        author: "Horizon Built-in".into(),
                        downloads: 0,
                        icon: None,
                        page: String::new(),
                        kind: crate::ha_launcher::browser::Kind::Mod,
                        license: "MIT / Apache-2.0".into(),
                        game_versions: vec![crate::ha_launcher::browser::GAME.into()],
                        loaders: vec!["horizon".into()],
                    };
                    self.catalog
                        .open_project_modal(&self.home, project, Some(id), None);
                }
            }
            Some(Action::CloseProjectModal) => {
                self.catalog.project_modal = None;
                self.catalog.modal_worker = None;
            }
            Some(Action::SelectModalVersion(v_idx)) => {
                if let Some(modal) = &mut self.catalog.project_modal {
                    modal.selected_version = v_idx;
                }
            }
            Some(Action::InstallModalProject) => {
                if let Some(modal) = self.catalog.project_modal.take() {
                    self.catalog.modal_worker = None;
                    if let Some(id) = modal.bundled_id {
                        self.toggle_bundled_mod(id)?;
                    } else if let Some(idx) = modal.catalog_index {
                        self.catalog.install(&self.home, idx);
                    }
                }
            }
            Some(Action::UiScale) => self.open_chooser(chooser::Kind::UiScale),
            Some(Action::ChooseUiScale(pct)) => {
                self.catalog.config.ui_scale_percent = pct;
                crate::ha_launcher::client::ui_theme::set_ui_scale_percent(pct);
                self.catalog.config.save(&self.home)?;
                self.chooser = None;
                self.catalog.status = format!(
                    "Launcher UI scale set to {}.",
                    self.catalog.config.ui_scale_label()
                );
            }
            // Video settings mutations
            Some(Action::RenderScaleDelta(delta)) => {
                self.modify_game_settings(|s| {
                    s.horizon.resolution_scale =
                        (s.horizon.resolution_scale as i32 + delta).clamp(25, 200) as u32
                });
            }
            Some(Action::RenderDistDelta(delta)) => {
                self.modify_game_settings(|s| {
                    s.render_distance = (s.render_distance + delta).clamp(2, 32);
                });
            }
            Some(Action::SimDistDelta(delta)) => {
                self.modify_game_settings(|s| {
                    s.simulation_distance = (s.simulation_distance + delta).clamp(5, 32);
                });
            }
            Some(Action::FovDelta(delta)) => {
                self.modify_game_settings(|s| {
                    s.fov = (s.fov + delta).clamp(30.0, 110.0);
                });
            }
            Some(Action::CycleMaxFps) => {
                self.modify_game_settings(|s| {
                    s.max_fps = match s.max_fps {
                        0..=45 => 60,
                        46..=75 => 90,
                        76..=105 => 120,
                        106..=200 => 260,
                        _ => 30,
                    };
                });
            }
            Some(Action::CycleGraphicsPreset) => {
                self.modify_game_settings(|s| {
                    s.graphics_preset = match s.graphics_preset.as_str() {
                        "fast" => "fancy".into(),
                        "fancy" => "fabulous".into(),
                        _ => "fast".into(),
                    };
                });
            }
            Some(Action::ToggleVsync) => {
                self.modify_game_settings(|s| s.vsync = !s.vsync);
            }
            Some(Action::ToggleSmoothLighting) => {
                self.modify_game_settings(|s| s.smooth_lighting = !s.smooth_lighting);
            }
            Some(Action::CycleClouds) => {
                self.modify_game_settings(|s| {
                    s.clouds = match s.clouds.as_str() {
                        "false" => "fast".into(),
                        "fast" => "true".into(),
                        _ => "false".into(),
                    };
                });
            }
            Some(Action::ToggleMenuBlur) => {
                self.modify_game_settings(|s| {
                    s.menu_blur = if s.menu_blur > 0 { 0 } else { 4 };
                });
            }
            // Experimental settings mutations
            Some(Action::ToggleSuperPerf) => {
                self.catalog.config.super_perf_mode = !self.catalog.config.super_perf_mode;
                if self.catalog.config.super_perf_mode {
                    self.catalog.config.battery_perf_mode = false;
                    self.catalog.config.renderer =
                        crate::ha_launcher::catalog::RendererMode::Vulkan;
                }
                crate::ha_launcher::client::ui_theme::motion::set_reduced_motion(
                    self.catalog.config.super_perf_mode || self.catalog.config.battery_perf_mode,
                );
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_experimental_to_game(&self.home);
                self.catalog.status = if self.catalog.config.super_perf_mode {
                    "Super Performance Mode enabled: fast chunk culling, minimal particles & Vulkan batching."
                } else {
                    "Super Performance Mode disabled."
                }
                .into();
            }
            Some(Action::ToggleBatteryPerf) => {
                self.catalog.config.battery_perf_mode = !self.catalog.config.battery_perf_mode;
                if self.catalog.config.battery_perf_mode {
                    self.catalog.config.super_perf_mode = false;
                    self.catalog.config.max_fps_mode = false;
                }
                crate::ha_launcher::client::ui_theme::motion::set_reduced_motion(
                    self.catalog.config.super_perf_mode || self.catalog.config.battery_perf_mode,
                );
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_experimental_to_game(&self.home);
                self.catalog.status = if self.catalog.config.battery_perf_mode {
                    "Battery Performance Mode enabled: 60 FPS cap with VSync and balanced workers."
                } else {
                    "Battery Performance Mode disabled."
                }
                .into();
            }
            Some(Action::ToggleMaxFpsMode) => {
                self.catalog.config.max_fps_mode = !self.catalog.config.max_fps_mode;
                if self.catalog.config.max_fps_mode {
                    self.catalog.config.battery_perf_mode = false;
                }
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_experimental_to_game(&self.home);
                self.catalog.status = if self.catalog.config.max_fps_mode {
                    "Max FPS Mode enabled: 260 FPS uncapped with VSync disabled."
                } else {
                    "Max FPS Mode disabled."
                }
                .into();
            }
            Some(Action::ToggleZeroLatencyTouch) => {
                self.catalog.config.zero_latency_touch = !self.catalog.config.zero_latency_touch;
                self.catalog.config.save(&self.home)?;
                self.catalog.status = if self.catalog.config.zero_latency_touch {
                    "Zero-Latency Touch Pipeline active."
                } else {
                    "Standard touch pipeline active."
                }
                .into();
            }
            Some(Action::ToggleExperimentalLeaves) => {
                self.catalog.config.experimental_leaf_culling ^= true;
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::ToggleFastChunkUpload) => {
                self.catalog.config.fast_chunk_upload = !self.catalog.config.fast_chunk_upload;
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_experimental_to_game(&self.home);
                self.catalog.status = if self.catalog.config.fast_chunk_upload {
                    "Fast Chunk Mesh Upload Boost active."
                } else {
                    "Standard chunk mesh upload active."
                }
                .into();
            }
            // Controls & Control Editor actions
            Some(Action::SelectControlMode(style)) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let mut touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                touch.switch_control_system(&game_home, style);
                self.catalog.status = format!(
                    "Control Mode set to {} (Active preset: '{}').",
                    style.label(),
                    touch.preset_name
                );
            }
            Some(Action::OpenControlEditor) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let mut tc = crate::ha_launcher::client::touch::TouchControls::default();
                tc.settings = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                tc.open_editor();
                self.control_editor = Some(tc);
            }
            Some(Action::CloseControlEditor) => {
                if let Some(mut tc) = self.control_editor.take() {
                    let game_home = self.catalog.config.game_home(&self.home);
                    if !tc.settings.is_default_preset() {
                        let _ = tc.settings.save_replace_preset(&game_home);
                    } else {
                        let _ = tc.settings.save_to(&game_home.join("horizon-touch.json"));
                    }
                    self.catalog.status = format!(
                        "Saved {} preset '{}'.",
                        tc.settings.control_style.label(),
                        tc.settings.preset_name
                    );
                }
            }
            Some(Action::ControlProfileChooser) => {
                self.open_chooser(chooser::Kind::ControlProfile);
            }
            Some(Action::ChooseControlProfile(idx)) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let mut touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                let style = touch.control_style;
                let presets =
                    crate::ha_launcher::client::touch::Settings::list_presets(&game_home, style);
                if let Some(meta) = presets.get(idx as usize) {
                    touch.select_preset(&game_home, style, &meta.id);
                    self.catalog.status = format!(
                        "Selected {} preset '{}' ({}).",
                        style.label(),
                        meta.name,
                        meta.description
                    );
                }
                self.chooser = None;
            }
            Some(Action::CopyActivePreset) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                self.catalog.config.preset_edit_mode = "copy".into();
                self.catalog.config.custom_profile_name = format!("{} Copy", touch.preset_name);
                self.catalog.config.custom_profile_desc = touch.preset_description.clone();
                self.catalog.editing = Some("profile_name");
                crate::ha_launcher::platform::show(&self.catalog.config.custom_profile_name);
                self.catalog.status = format!(
                    "Step 1/2: Enter new {} preset name and press Enter.",
                    touch.control_style.label()
                );
            }
            Some(Action::EditActivePresetMeta) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                if touch.is_default_preset() {
                    self.catalog.status = format!(
                        "{} Default preset is protected and cannot be renamed or overwritten. Use 'Copy Preset' to create an editable copy.",
                        touch.control_style.label()
                    );
                } else {
                    self.catalog.config.preset_edit_mode = "edit".into();
                    self.catalog.config.custom_profile_name = touch.preset_name.clone();
                    self.catalog.config.custom_profile_desc = touch.preset_description.clone();
                    self.catalog.editing = Some("profile_name");
                    crate::ha_launcher::platform::show(&self.catalog.config.custom_profile_name);
                    self.catalog.status = format!(
                        "Step 1/2: Edit {} preset name and press Enter.",
                        touch.control_style.label()
                    );
                }
            }
            Some(Action::SaveControlProfileAsNew) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                self.catalog.config.preset_edit_mode = "copy".into();
                self.catalog.config.custom_profile_name = format!("{} Copy", touch.preset_name);
                self.catalog.config.custom_profile_desc = touch.preset_description.clone();
                self.catalog.editing = Some("profile_name");
                crate::ha_launcher::platform::show(&self.catalog.config.custom_profile_name);
                self.catalog.status = format!(
                    "Step 1/2: Enter new {} preset name and press Enter.",
                    touch.control_style.label()
                );
            }
            Some(Action::ExportControlProfile) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                match touch.export_profile(&self.home, &game_home, &touch.preset_id) {
                    Ok(path) => {
                        let file_name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let _ = crate::ha_launcher::platform::open_documents("reports");
                        self.catalog.status = format!(
                            "Exported '{}' to Reports & controls/{}/{}.json.",
                            file_name,
                            touch.control_style.storage_subdir(),
                            touch.preset_id
                        );
                    }
                    Err(e) => self.catalog.status = e.to_string(),
                }
            }
            Some(Action::ImportControlProfile) => {
                let game_home = self.catalog.config.game_home(&self.home);
                let touch = crate::ha_launcher::client::touch::Settings::load_from(
                    &game_home.join("horizon-touch.json"),
                );
                let _ = std::fs::create_dir_all(
                    game_home
                        .join("controls")
                        .join(touch.control_style.storage_subdir()),
                );
                let _ = crate::ha_launcher::platform::open_documents(
                    crate::ha_launcher::document_store::ROOT,
                );
                self.catalog.status = format!(
                    "Place any .json preset file in controls/{}/ and select it under {} Preset Selector.",
                    touch.control_style.storage_subdir(),
                    touch.control_style.label()
                );
            }
            Some(Action::MouseSensDelta(delta)) => {
                self.modify_game_settings(|s| {
                    s.sensitivity = (s.sensitivity + delta).clamp(0.05, 1.0);
                });
            }
            Some(Action::TouchSensDelta(delta)) => {
                self.modify_touch_settings(|t| {
                    t.sensitivity = (t.sensitivity + delta).clamp(0.10, 3.0);
                });
            }
            Some(Action::VirtualMouseSpeedDelta(delta)) => {
                self.modify_touch_settings(|t| {
                    t.virtual_mouse_sensitivity =
                        (t.virtual_mouse_sensitivity + delta).clamp(0.25, 3.0);
                });
            }
            Some(Action::ButtonScaleDelta(delta)) => {
                self.modify_touch_settings(|t| {
                    t.button_scale = (t.button_scale + delta).clamp(0.60, 1.60);
                });
            }
            Some(Action::ToggleControlScheme) => {
                self.modify_touch_settings(|t| {
                    t.mode = match t.mode {
                        crate::ha_launcher::client::touch::Mode::Crosshair => {
                            crate::ha_launcher::client::touch::Mode::Tap
                        }
                        crate::ha_launcher::client::touch::Mode::Tap => {
                            crate::ha_launcher::client::touch::Mode::Dpad
                        }
                        crate::ha_launcher::client::touch::Mode::Dpad => {
                            crate::ha_launcher::client::touch::Mode::Crosshair
                        }
                    };
                });
            }
            Some(Action::ToggleSplitControls) => {
                self.modify_touch_settings(|t| t.toggle_split_touch());
            }
            Some(Action::ToggleSprintLatch) => {
                self.modify_touch_settings(|t| t.sprint_toggle = !t.sprint_toggle);
            }
            Some(Action::ToggleLeftHanded) => {
                self.modify_touch_settings(|t| t.left_handed = !t.left_handed);
            }
            Some(Action::ToggleInvertY) => {
                let mut next = false;
                self.modify_game_settings(|s| {
                    s.invert_y = !s.invert_y;
                    next = s.invert_y;
                });
                self.modify_touch_settings(|t| t.invert_y = next);
            }
            Some(Action::ToggleGyro) => {
                self.modify_touch_settings(|t| t.gyroscope = !t.gyroscope);
            }
            Some(Action::GyroSensDelta(delta)) => {
                self.modify_touch_settings(|t| {
                    t.gyro_sensitivity = (t.gyro_sensitivity + delta).clamp(0.10, 3.0);
                });
            }
            Some(Action::ToggleVirtualMouseEnabled) => {
                self.modify_touch_settings(|t| {
                    t.virtual_mouse_enabled = !t.virtual_mouse_enabled;
                });
            }
            Some(Action::PointerSizeDelta(delta)) => {
                self.modify_touch_settings(|t| {
                    t.virtual_mouse_pointer_scale =
                        (t.virtual_mouse_pointer_scale + delta).clamp(0.50, 2.00);
                });
            }
            Some(Action::CycleJoystickZone) => {
                self.modify_touch_settings(|t| {
                    t.joystick_style.move_area = t.joystick_style.move_area.next();
                });
            }
            Some(Action::ToggleTouchUiVibrate) => {
                self.modify_touch_settings(|t| t.ui_vibrate = !t.ui_vibrate);
            }
            Some(Action::ToggleControlHub) => {
                self.modify_touch_settings(|t| t.show_control_hub = !t.show_control_hub);
            }
            Some(Action::ToggleTouchVibrate) => {
                self.modify_touch_settings(|t| t.vibrate = !t.vibrate);
            }
            Some(Action::ToggleAutoJump) => {
                self.modify_game_settings(|s| s.auto_jump = !s.auto_jump);
            }
            Some(Action::ToggleInventoryControls) => {
                self.modify_touch_settings(|t| t.inventory_controls = !t.inventory_controls);
            }
            Some(Action::Immersive) => {
                self.catalog.config.screen.immersive ^= true;
                self.catalog.config.save(&self.home)?;
                self.configure_screen();
            }
            Some(Action::GameDisplay(option)) => self.open_chooser(chooser::Kind::Display(option)),
            Some(Action::ChooseDisplay(option, value)) => {
                self.modify_game_settings(|s| option.set(s, value));
                self.configure_screen();
                self.chooser = None;
            }
            Some(Action::DisplayMarginDelta(option, delta)) => {
                self.modify_game_settings(|s| option.set(s, option.value(s) + delta));
            }
            Some(Action::CacheBudget) => self.open_chooser(chooser::Kind::CacheBudget),
            Some(Action::ChooseCacheBudget(mib)) => {
                self.catalog.config.cache_budget_mib = mib.min(1024);
                self.catalog.config.save(&self.home)?;
                self.chooser = None;
                self.catalog.status = "Disposable cache budget saved. Applies on next Play; not a total RAM or VRAM limit.".into();
            }
            Some(Action::ToggleBundled(id)) => {
                self.toggle_bundled_mod(id)?;
            }
            Some(Action::GameFiles) => {
                self.catalog.status = if crate::ha_launcher::platform::open_documents(crate::ha_launcher::document_store::ROOT) {
                    "Game files opened. Worlds, mods, packs, shaders and reports are available here."
                } else { "Open system Files > Starling." }.into();
            }
            Some(Action::WorldFiles) => {
                let id = crate::ha_launcher::document_store::folder_id(
                    self.catalog.config.profile,
                    "worlds",
                );
                self.catalog.status = if crate::ha_launcher::platform::open_documents(&id) {
                    "In Android Files, select a complete world folder, then Copy to a folder you choose."
                } else { "Open system Files > Starling > Worlds. Copy complete world folders while the game is closed." }.into();
            }
            Some(Action::WorkerLimit) => self.open_chooser(chooser::Kind::WorkerLimit),
            Some(Action::ChooseWorkerLimit(limit)) => {
                self.catalog.config.worker_limit = limit.min(64);
                self.catalog.config.save(&self.home)?;
                self.chooser = None;
                self.catalog.status = "Chunk worker ceiling saved. Applies on the next Play; other engine threads are unchanged.".into();
            }
            Some(Action::DisplayHz) => self.open_chooser(chooser::Kind::DisplayHz),
            Some(Action::ChooseDisplayHz(hz)) => {
                self.catalog.config.device.display_hz = hz;
                self.catalog.config.device.sanitize();
                self.catalog.config.save(&self.home)?;
                crate::ha_launcher::device_runtime::configure(self.catalog.config.device);
                self.chooser = None;
            }
            Some(Action::PerformanceHints) => {
                self.catalog.config.device.performance_hints ^= true;
                self.catalog.status="ADPF gives Android CPU frame-work hints on supported devices. It does not cap FPS or guarantee a speedup.".into();
                self.catalog.config.save(&self.home)?;
                crate::ha_launcher::device_runtime::configure(self.catalog.config.device);
            }
            Some(Action::GpuProfile) => {
                self.catalog.config.device.gpu_profile ^= true;
                self.catalog.status="Detailed GPU profiling records diagnostics and has overhead. Reports remain on this device.".into();
                self.catalog.config.save(&self.home)?;
                crate::ha_launcher::device_runtime::configure(self.catalog.config.device);
            }

            Some(Action::ModSource(origin)) => {
                self.catalog.config.mod_source = origin;
                self.catalog.config.save(&self.home)?;
                self.catalog.offset = 0;
                self.catalog.browse(&self.home);
            }
            Some(Action::ShaderSource(origin)) => {
                self.catalog.config.shader_source = origin;
                self.catalog.config.save(&self.home)?;
                self.catalog.offset = 0;
                self.catalog.browse(&self.home);
            }
            Some(Action::OpenFolder(kind)) => {
                crate::ha_launcher::platform::hide();
                let folder = match kind {
                    crate::ha_launcher::client::content_files::Kind::Mods => "mods",
                    crate::ha_launcher::client::content_files::Kind::Packs => "packs",
                    crate::ha_launcher::client::content_files::Kind::Shaders => "shaders",
                };
                let id = crate::ha_launcher::document_store::folder_id(
                    self.catalog.config.profile,
                    folder,
                );
                self.catalog.status = if crate::ha_launcher::platform::open_documents(&id) {
                    "Opened in Files. Return here after copying files.".into()
                } else {
                    "Open the system Files app and choose Starling.".into()
                };
            }
            Some(Action::Import(kind)) => {
                crate::ha_launcher::platform::hide();
                let home = self.catalog.config.game_home(&self.home);
                if let Err(e) = crate::ha_launcher::documents::begin(kind, home) {
                    self.catalog.status = e;
                }
            }
            Some(Action::ToggleSection(i)) => {
                self.catalog.sections[i] = !self.catalog.sections[i];
                self.catalog.scroll = 0.0;
            }
            Some(Action::ToggleLocal(i)) => self.catalog.toggle_local(&self.home, i),
            Some(Action::DeleteLocal(i)) => {
                self.catalog.pending_delete = self.catalog.local.get(i).cloned();
                if let Some(item) = &self.catalog.pending_delete {
                    self.chooser = Some(super::chooser::Chooser::confirm_delete(item.file.clone()));
                }
            }
            Some(Action::ConfirmDeleteLocal) => {
                self.catalog.remove_local(&self.home);
                self.chooser = None;
            }
            Some(Action::Repository) => {
                self.catalog.status = if crate::ha_launcher::platform::open_repository() {
                    "Repository opened in browser."
                } else {
                    "No browser available to open the repository."
                }
                .into();
            }
            Some(Action::Account) => {
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
                self.login.refresh_status();
                self.login.visible = true;
                self.login.offline = false;
                self.login.ely = false;
                if self.login.signed_in {
                    // Already signed in: open the selector, with the current
                    // Microsoft/Ely.by account called out, instead of asking
                    // the player to choose a provider again.
                    self.login.providers = false;
                    self.login.choosing = true;
                    self.login.account_offset = 0;
                } else {
                    self.login.providers = true;
                    self.login.choosing = false;
                }
            }
            Some(Action::AddAccount) => {
                self.login.choosing = false;
                self.login.providers = true;
                self.login.offline = false;
                self.login.ely = false;
                self.login.visible = true;
            }
            Some(Action::OfflineAccount | Action::MicrosoftAccount) => {
                self.login.providers = false;
                self.login.offline = matches!(action, Some(Action::OfflineAccount));
                self.login.ely = false;
                self.login.choosing = false;
                self.login.visible = true;
            }
            Some(Action::SavedAccounts) => {
                self.login.providers = false;
                self.login.refresh_status();
                self.login.choosing = true;
                self.login.ely = false;
            }
            Some(Action::SavedPage(next)) => {
                if next && self.login.account_offset + 5 < self.login.players.len() {
                    self.login.account_offset += 5;
                } else if !next {
                    self.login.account_offset = self.login.account_offset.saturating_sub(5);
                }
            }
            Some(Action::SelectPlayer(key)) => {
                let key = key.as_str();
                let dir = crate::accounts::dir();
                let _ = starling_account::select_profile_if(&dir, key, &|| false);
                if let Some(p) = starling_account::Accounts::load(&dir).player() {
                    self.catalog.config.name = p.name().to_owned();
                    let _ = self.catalog.config.save(&self.home);
                }
                self.login.refresh_status();
                self.login.menu_for = None;
                self.login.confirm_delete = None;
                self.dock_preview = None;
            }
            Some(Action::SelectOffline) => {
                let name = self.catalog.config.name.trim().to_owned();
                if starling_account::valid_offline_name(&name) {
                    let dir = crate::accounts::dir();
                    let _ = starling_account::add_offline_if(&dir, &name, &|| false);
                }
                self.catalog.config.save(&self.home)?;
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
                self.login.hide();
                self.login.choosing = false;
                self.login.refresh_status();
                self.dock_preview = None;
            }
            Some(Action::DeletePlayer(key)) => {
                let key = key.as_str();
                let dir = crate::accounts::dir();
                let _ = starling_account::remove_profile_if(
                    &*crate::accounts::store(),
                    &dir,
                    key,
                    &|| false,
                );
                self.login.menu_for = None;
                self.login.confirm_delete = None;
                self.login.refresh_status();
                self.catalog.config.name = self
                    .login
                    .profile
                    .clone()
                    .unwrap_or_default();
                let _ = self.catalog.config.save(&self.home);
                self.dock_preview = None;
            }
            Some(Action::RefreshPlayer(key)) => {
                let key = key.as_str().to_owned();
                let (tx, rx) = std::sync::mpsc::channel();
                self.login.refresh_rx = Some(rx);
                let store = crate::accounts::store();
                let dir = crate::accounts::dir();
                std::thread::spawn(move || {
                    let _ = tx.send(starling_account::activate_profile(
                        &starling_account::Endpoints::live(),
                        &*store,
                        &dir,
                        &key,
                        &|| false,
                    ));
                });
            }
            Some(Action::CopyPlayerUuid(key)) => {
                let key = key.as_str();
                let accounts = starling_account::Accounts::load(&crate::accounts::dir());
                let text = accounts
                    .players()
                    .iter()
                    .find(|p| p.key() == key)
                    .map(|p| match p {
                        starling_account::Player::Account(a) => a.uuid.clone(),
                        starling_account::Player::Offline(n) => n.clone(),
                    })
                    .unwrap_or_default();
                if !text.is_empty() {
                    let _ = crate::ha_launcher::platform::copy_login_code(&text);
                }
                self.login.menu_for = None;
            }
            Some(Action::AccountMenu(key)) => {
                let key = key.as_str();
                if self.login.menu_for.as_deref() == Some(key) {
                    self.login.menu_for = None;
                    self.login.confirm_delete = None;
                } else {
                    self.login.menu_for = Some(key.to_owned());
                    self.login.confirm_delete = None;
                }
            }
            Some(Action::ConfirmDeletePlayer(key)) => {
                self.login.confirm_delete = Some(key.as_str().to_owned());
            }
            Some(Action::CloseAccountMenu) => {
                self.login.menu_for = None;
                self.login.confirm_delete = None;
            }
            Some(Action::ElySignIn) => {
                self.login.providers = false;
                self.login.close();
                self.login.ely = true;
                self.login.visible = true;
            }
            Some(Action::SubmitEly) => {
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
                if !self.login.pending() {
                    self.login.start_ely();
                }
            }
            Some(Action::CloseLogin) => {
                self.login.hide();
                crate::ha_launcher::platform::hide();
                self.catalog.editing = None;
            }
            Some(Action::DeviceSignIn) => {
                self.login
                    .start_device(&self.catalog.config.microsoft_client_id);
            }
            Some(Action::CopyLoginCode) => self.login.copy_code(),
            Some(Action::CancelLogin) => {
                self.login.close();
                self.login.visible = true;
            }
            Some(Action::ReviewApp) => self.login.review_app(),
            Some(Action::SignIn) => {
                self.login.start(&self.catalog.config.microsoft_client_id);
            }
            Some(Action::SignOut) => {
                self.login.sign_out();
            }
            Some(Action::LoginLink) => self.login.open_link(),
            Some(Action::Page(page)) => {
                if page == Page::Accounts {
                    self.catalog.scroll = 0.0;
                    self.login.refresh_status();
                }
                self.catalog.editing = None;
                self.catalog.project_modal = None;
                self.catalog.modal_worker = None;
                if crate::ha_launcher::platform::active() {
                    crate::ha_launcher::platform::hide();
                }
                if page == Page::Settings && self.catalog.page != Page::Settings {
                    // Zalith has no settings hub: entering Settings opens its first category.
                    self.catalog.settings_category = SettingsCategory::Video;
                }
                self.catalog.page = page;
                self.catalog.scroll = 0.0;
                self.error = None;
                self.catalog.offset = 0;
                self.catalog.browse(&self.home);
            }
            Some(Action::Play) => self.action(events)?,
            Some(Action::ChooseSetupDestination(directly)) => {
                self.setup_destination_open = false;
                self.catalog.config.open_directly = directly;
                self.catalog.config.onboarding =
                    crate::ha_launcher::catalog::OnboardingState::Chosen;
                self.action(events)?;
            }
            Some(Action::Search) => {
                crate::ha_launcher::platform::hide();
                self.catalog.offset = 0;
                self.catalog.search(&self.home);
            }
            Some(Action::FinishNameEdit) => {
                if self.catalog.editing == Some("name") {
                }
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
                self.catalog.config.touch_name_changed();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::Field(name)) => {
                if let Some(value) = self.login.field(name) {
                    self.catalog.editing = Some(name);
                    if name == "ely_password" || name == "ely_otp" {
                        crate::ha_launcher::platform::show_secret(value);
                    } else {
                        crate::ha_launcher::platform::show(value);
                    }
                    return Ok(());
                }
                if name == "render_scale" {
                    self.catalog.render_scale_text = self
                        .catalog
                        .config
                        .game_render_scale(&self.home)
                        .percent()
                        .to_string();
                    self.chooser = None;
                }
                self.catalog.editing = Some(name);
                let initial = match name {
                    "name" => &self.catalog.config.name,
                    "profile_name" => &self.catalog.config.custom_profile_name,
                    "profile_desc" => &self.catalog.config.custom_profile_desc,
                    "server" => &self.catalog.config.server,
                    "render_scale" => &self.catalog.render_scale_text,
                    "client_id" => &self.catalog.config.microsoft_client_id,
                    "theme_bg" => &self.catalog.config.theme.custom_bg_hex,
                    "theme_surface" => &self.catalog.config.theme.custom_surface_hex,
                    "theme_accent" => &self.catalog.config.theme.custom_accent_hex,
                    "theme_grad_start" => &self.catalog.config.theme.gradient_start_hex,
                    "theme_grad_mid" => &self.catalog.config.theme.gradient_mid_hex,
                    "theme_grad_end" => &self.catalog.config.theme.gradient_end_hex,
                    "installed_search" => &self.catalog.installed_query,
                    "fm_rename" | "fm_new_folder" => &self.catalog.fm_input_text,
                    _ => &self.catalog.query,
                };
                crate::ha_launcher::platform::show(initial);
            }
            Some(Action::Install(i)) => self.catalog.install(&self.home, i),
            Some(Action::Next) => {
                self.catalog.offset += 12;
                self.catalog.search(&self.home);
            }
            Some(Action::Previous) => {
                self.catalog.offset = self.catalog.offset.saturating_sub(12);
                self.catalog.search(&self.home);
            }
            Some(Action::Profile) => self.open_chooser(chooser::Kind::Profile),
            Some(Action::Renderer) => self.open_chooser(chooser::Kind::Renderer),
            Some(Action::RenderScale) => self.open_chooser(chooser::Kind::RenderScale),
            Some(Action::ChooseRenderScale(scale)) => {
                self.catalog.config.set_game_render_scale(&self.home, scale);
                self.chooser = None;
            }
            Some(Action::InputHost) => self.open_chooser(chooser::Kind::InputHost),
            Some(Action::ChooseInputHost(mode)) => {
                self.catalog.config.input_host = mode;
                self.catalog.config.save(&self.home)?;
                self.chooser = None;
                crate::ha_launcher::configure_input_mode(mode);
            }
            Some(Action::ChooseRenderer(mode)) => {
                self.catalog.config.renderer = mode;
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_renderer_to_game(&self.home);
                self.chooser = None;
            }
            Some(Action::ChooseProfile(profile)) => {
                std::fs::create_dir_all(if profile == 0 {
                    self.home.clone()
                } else {
                    self.home
                        .join("profiles")
                        .join(format!("profile-{profile}"))
                })?;
                self.catalog.config.profile = profile;
                self.catalog.config.save(&self.home)?;
                self.catalog.refresh(&self.home);
                crate::ha_launcher::display::migrate_preferences(&self.catalog.config, &self.home);
                self.configure_screen();
                self.chooser = None;
            }
            Some(Action::SelectAndPlay(profile)) => {
                std::fs::create_dir_all(if profile == 0 {
                    self.home.clone()
                } else {
                    self.home
                        .join("profiles")
                        .join(format!("profile-{profile}"))
                })?;
                self.catalog.config.profile = profile;
                self.catalog.config.save(&self.home)?;
                self.catalog.refresh(&self.home);
                crate::ha_launcher::display::migrate_preferences(&self.catalog.config, &self.home);
                self.configure_screen();
                self.action(events)?;
            }
            Some(Action::DeleteProfile(profile)) => {
                self.chooser = Some(super::chooser::Chooser::confirm_delete_profile(profile));
            }
            Some(Action::ConfirmDeleteProfile(profile)) => {
                // Profile 0 is the game folder itself: it has no Delete.
                if profile != 0 {
                    let dir = self
                        .home
                        .join("profiles")
                        .join(format!("profile-{profile}"));
                    if let Err(e) = std::fs::remove_dir_all(&dir)
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        self.catalog.status =
                            format!("Profile {} was not deleted: {e}", profile + 1);
                    }
                    if self.catalog.config.profile == profile {
                        self.catalog.config.profile = 0;
                        self.catalog.config.save(&self.home)?;
                        self.catalog.refresh(&self.home);
                        self.configure_screen();
                    }
                }
                self.open_chooser(chooser::Kind::Profile);
            }
            Some(Action::Dismiss) => {
                self.setup_destination_open = false;
                self.exit_confirmation = false;
                self.chooser = None;
            }
            Some(Action::Logs) => {
                self.catalog.status = crate::ha_launcher::diagnostics::summary(&self.home);
                if let Ok(error) = std::fs::read_to_string(self.home.join("android-error.txt")) {
                    self.catalog.status = format!(
                        "Last handled error: {}. {}",
                        crate::ha_launcher::diagnostics::redact(&error),
                        self.catalog.status
                    );
                }
                self.diagnostics_modal_open = true;
            }
            Some(Action::CloseDiagnosticsSummary) => {
                self.diagnostics_modal_open = false;
            }
            Some(Action::OpenReportsFolder) => {
                self.diagnostics_modal_open = false;
                self.catalog.status = if crate::ha_launcher::platform::open_documents("reports") {
                    "Opened Reports folder in system Files.".into()
                } else {
                    "Reports are saved in Starling's diagnostics.".into()
                };
            }
            Some(Action::ToggleOpenDirectly) => {
                self.catalog.config.open_directly = !self.catalog.config.open_directly;
                self.catalog.config.save(&self.home)?;
                self.catalog.status = if self.catalog.config.open_directly {
                    format!(
                        "Starling now opens directly in profile {}. Press Launcher in the H menu or the pause menu to come back.",
                        self.catalog.config.profile + 1
                    )
                } else {
                    "Starling opens in the launcher.".into()
                };
            }
            Some(Action::ToggleLauncherAnimations) => {
                self.catalog.config.disable_launcher_animations =
                    !self.catalog.config.disable_launcher_animations;
                crate::ha_launcher::client::ui_theme::motion::set_launcher_animations_disabled(
                    self.catalog.config.disable_launcher_animations,
                );
                self.catalog.config.save(&self.home)?;
                self.catalog.status = if self.catalog.config.disable_launcher_animations {
                    "Launcher animations disabled (instant page & modal transitions)."
                } else {
                    "Launcher animations enabled."
                }
                .into();
            }
            Some(Action::ToggleGameAnimations) => {
                let next = !self.catalog.config.disable_game_animations;
                self.catalog.config.disable_game_animations = next;
                crate::ha_launcher::client::ui_theme::motion::set_game_animations_disabled(next);
                self.catalog.config.save(&self.home)?;
                self.catalog.config.apply_experimental_to_game(&self.home);
                self.modify_touch_settings(|t| t.disable_game_animations = next);
                self.catalog.status = if next {
                    "In-game animations disabled (static textures, instant FOV/menus, no view bobbing)."
                } else {
                    "In-game animations enabled."
                }
                .into();
            }
            Some(Action::ExportDiagnostics) if self.diagnostic_export.is_none() => {
                let home = self.home.clone();
                let (sender, receiver) = mpsc::channel();
                self.diagnostic_export = Some(receiver);
                self.catalog.status =
                    "Preparing local diagnostic ZIP. No upload; review before sharing.".into();
                std::thread::spawn(move || {
                    let result = crate::ha_launcher::diagnostics::export(&home).map(|p| {
                        p.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    });
                    let _ = sender.send(result);
                });
            }
            Some(Action::ExportDiagnostics) => {}
            Some(Action::RecordPerformance) => {
                self.catalog.config.record_performance = !self.catalog.config.record_performance;
                if !self.catalog.config.record_performance {
                    crate::ha_launcher::performance::stop();
                }
                self.catalog.config.save(&self.home)?;
                self.catalog.status = if self.catalog.config.record_performance {
                    "Recording starts on Play. Detailed timings add overhead. Return here to save the report."
                } else { "Performance recording off." }.into();
            }
            Some(Action::ExportPerformance) => {
                self.catalog.status = match crate::ha_launcher::performance::export(&self.home) {
                    Ok(()) => "Reports opened in Files. Copy or share a report from there.".into(),
                    Err(e) => e,
                };
            }
            Some(Action::SelectThemePreset(preset)) => {
                self.catalog.config.theme.apply_preset(preset);
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
                self.catalog.status = format!("Applied '{}' theme.", preset.label());
            }
            Some(Action::SetThemeAppearance(appearance)) => {
                self.catalog.config.theme.appearance = appearance;
                if self.catalog.config.theme.preset
                    == crate::ha_launcher::client::ui_theme::ThemePreset::DaylightFrost
                    && appearance == crate::ha_launcher::client::ui_theme::ThemeAppearance::Dark
                {
                    self.catalog.config.theme.preset =
                        crate::ha_launcher::client::ui_theme::ThemePreset::ObsidianViolet;
                }
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
                self.catalog.status = format!("Switched to {}.", appearance.label());
            }
            Some(Action::SetThemeBackgroundMode(mode)) => {
                self.catalog.config.theme.background_mode = mode;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
                self.catalog.status = format!("Background style set to {}.", mode.label());
            }
            Some(Action::SetGradientDirection(dir)) => {
                self.catalog.config.theme.gradient_direction = dir;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Gradient;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
                self.catalog.status = format!("Gradient direction set to {}.", dir.label());
            }
            Some(Action::ToggleGradientThreeStops) => {
                self.catalog.config.theme.use_three_stops =
                    !self.catalog.config.theme.use_three_stops;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Gradient;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::StepGradientMidPos(dir)) => {
                let cur = self.catalog.config.theme.gradient_mid_pos;
                let next = if dir >= 0 {
                    if cur < 0.35 {
                        0.50
                    } else if cur < 0.65 {
                        0.75
                    } else {
                        0.25
                    }
                } else if cur > 0.65 {
                    0.50
                } else {
                    0.25
                };
                self.catalog.config.theme.gradient_mid_pos = next;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Gradient;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::SelectAccentSwatch(rgb)) => {
                self.catalog.config.theme.custom_accent_hex =
                    crate::ha_launcher::client::ui_theme::format_hex_color(rgb);
                self.catalog.config.theme.preset =
                    crate::ha_launcher::client::ui_theme::ThemePreset::Custom;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::SelectBgSwatch(rgb)) => {
                self.catalog.config.theme.custom_bg_hex =
                    crate::ha_launcher::client::ui_theme::format_hex_color(rgb);
                self.catalog.config.theme.preset =
                    crate::ha_launcher::client::ui_theme::ThemePreset::Custom;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Solid;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::SelectGradStartSwatch(rgb)) => {
                self.catalog.config.theme.gradient_start_hex =
                    crate::ha_launcher::client::ui_theme::format_hex_color(rgb);
                self.catalog.config.theme.preset =
                    crate::ha_launcher::client::ui_theme::ThemePreset::Custom;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Gradient;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::SelectGradEndSwatch(rgb)) => {
                self.catalog.config.theme.gradient_end_hex =
                    crate::ha_launcher::client::ui_theme::format_hex_color(rgb);
                self.catalog.config.theme.preset =
                    crate::ha_launcher::client::ui_theme::ThemePreset::Custom;
                self.catalog.config.theme.background_mode =
                    crate::ha_launcher::client::ui_theme::BackgroundMode::Gradient;
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
            }
            Some(Action::ResetTheme) => {
                self.catalog.config.theme =
                    crate::ha_launcher::client::ui_theme::LauncherThemeConfig::default();
                crate::ha_launcher::client::ui_theme::set_active_theme(
                    self.catalog.config.theme.resolve(),
                );
                self.anim.trigger_theme_pulse();
                self.catalog.config.save(&self.home)?;
                self.catalog.status = "Theme reset to Horizon default (Obsidian Violet).".into();
            }
            Some(Action::SkipIntro) => {
                self.anim.intro_done = true;
            }
            Some(Action::SetInstalledSubTab(tab)) => {
                self.catalog.installed_sub_tab = tab;
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
                self.catalog.scroll = 0.0;
                if tab == crate::ha_launcher::catalog::InstalledSubTab::FileManager {
                    self.catalog.refresh_fm(&self.home);
                }
                self.anim.trigger_page_transition();
            }
            Some(Action::SetInstalledFilter(filter)) => {
                self.catalog.installed_filter = filter;
                self.catalog.scroll = 0.0;
            }
            Some(Action::CycleInstalledSort) => {
                self.catalog.installed_sort = self.catalog.installed_sort.next();
                self.catalog.sort_local_items();
                self.catalog.scroll = 0.0;
            }
            Some(Action::ExportLocal(idx)) => {
                if let Some(item) = self.catalog.local.get(idx).cloned() {
                    let game_home = self.catalog.config.game_home(&self.home);
                    let direct = game_home.join(&item.file);
                    let path = if direct.exists() {
                        direct
                    } else {
                        game_home.join(item.kind.folder()).join(&item.file)
                    };
                    self.catalog.status = match crate::ha_launcher::documents::export_file(
                        &self.home,
                        self.catalog.config.profile,
                        &path,
                    ) {
                        Ok(msg) => msg,
                        Err(e) => e,
                    };
                }
            }
            Some(Action::FmNavigateRoot(rel)) => {
                self.catalog.fm_navigate(&self.home, (*rel).to_owned());
            }
            Some(Action::FmBreadcrumb(depth)) => {
                if depth == 0 {
                    self.catalog.fm_navigate(&self.home, String::new());
                } else {
                    let target = self
                        .catalog
                        .fm_current_dir
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .take(depth)
                        .collect::<Vec<_>>()
                        .join("/");
                    self.catalog.fm_navigate(&self.home, target);
                }
            }
            Some(Action::FmBack) => {
                let _ = self.catalog.fm_back(&self.home);
            }
            Some(Action::FmForward) => {
                let _ = self.catalog.fm_forward(&self.home);
            }
            Some(Action::FmUp) => {
                self.catalog.fm_up(&self.home);
            }
            Some(Action::FmOpenEntry(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx).cloned() {
                    if entry.is_dir {
                        self.catalog.fm_navigate(&self.home, entry.rel_path);
                    } else {
                        let game_home = self.catalog.config.game_home(&self.home);
                        match crate::ha_launcher::document_store::fm_details(
                            &self.home,
                            &game_home,
                            &entry.rel_path,
                        ) {
                            Ok(details) => {
                                self.catalog.fm_modal =
                                    Some(crate::ha_launcher::catalog::FmModal::Details(details));
                            }
                            Err(e) => self.catalog.status = e,
                        }
                    }
                }
            }
            Some(Action::FmToggleSelect(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx) {
                    let rel = entry.rel_path.clone();
                    if !self.catalog.fm_selected.remove(&rel) {
                        self.catalog.fm_selected.insert(rel);
                    }
                }
            }
            Some(Action::FmSelectAll) => {
                for entry in &self.catalog.fm_entries {
                    self.catalog.fm_selected.insert(entry.rel_path.clone());
                }
            }
            Some(Action::FmClearSelection) => {
                self.catalog.fm_selected.clear();
            }
            Some(Action::FmCopy) => {
                self.catalog.fm_copy_or_cut(&self.home, false);
            }
            Some(Action::FmCut) => {
                self.catalog.fm_copy_or_cut(&self.home, true);
            }
            Some(Action::FmPaste) => {
                self.catalog.fm_paste_here(&self.home);
            }
            Some(Action::FmImportHere) => {
                let game_home = self.catalog.config.game_home(&self.home);
                match crate::ha_launcher::document_store::resolve_fm_path(
                    &self.home,
                    &game_home,
                    &self.catalog.fm_current_dir,
                ) {
                    Ok(target_dir) => {
                        if let Err(e) = crate::ha_launcher::documents::begin_into_dir(target_dir) {
                            self.catalog.status = e;
                        }
                    }
                    Err(e) => self.catalog.status = e,
                }
            }
            Some(Action::FmOpenNewFolder) => {
                self.catalog.fm_input_text = "New Folder".into();
                self.catalog.fm_modal = Some(crate::ha_launcher::catalog::FmModal::NewFolder);
                self.catalog.editing = Some("fm_new_folder");
                crate::ha_launcher::platform::show(&self.catalog.fm_input_text);
            }
            Some(Action::FmSubmitNewFolder) => {
                self.catalog.fm_submit_new_folder(&self.home);
            }
            Some(Action::FmOpenRename(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx).cloned() {
                    if crate::ha_launcher::document_store::is_protected_root_folder(&entry.rel_path)
                    {
                        self.catalog.status =
                            "Built-in profile root folders cannot be renamed.".into();
                    } else {
                        self.catalog.fm_input_text = entry.name;
                        self.catalog.fm_modal =
                            Some(crate::ha_launcher::catalog::FmModal::Rename {
                                target_rel: entry.rel_path,
                            });
                        self.catalog.editing = Some("fm_rename");
                        crate::ha_launcher::platform::show(&self.catalog.fm_input_text);
                    }
                }
            }
            Some(Action::FmOpenRenameSelected) => {
                if let Some(rel) = self.catalog.fm_selected.iter().next().cloned() {
                    if crate::ha_launcher::document_store::is_protected_root_folder(&rel) {
                        self.catalog.status =
                            "Built-in profile root folders cannot be renamed.".into();
                    } else {
                        let cur_name = rel.rsplit_once('/').map_or(rel.as_str(), |(_, n)| n);
                        self.catalog.fm_input_text = cur_name.to_owned();
                        self.catalog.fm_modal =
                            Some(crate::ha_launcher::catalog::FmModal::Rename { target_rel: rel });
                        self.catalog.editing = Some("fm_rename");
                        crate::ha_launcher::platform::show(&self.catalog.fm_input_text);
                    }
                } else {
                    self.catalog.status = "Select a single file or folder to rename.".into();
                }
            }
            Some(Action::FmSubmitRename) => {
                self.catalog.fm_submit_rename(&self.home);
            }
            Some(Action::FmRequestDeleteSingle(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx).cloned() {
                    if crate::ha_launcher::document_store::is_protected_root_folder(&entry.rel_path)
                    {
                        self.catalog.status =
                            "Built-in profile root folders cannot be deleted.".into();
                    } else {
                        self.catalog.fm_modal =
                            Some(crate::ha_launcher::catalog::FmModal::ConfirmDelete {
                                paths: vec![entry.rel_path],
                            });
                    }
                }
            }
            Some(Action::FmRequestDeleteSelected) => {
                if self.catalog.fm_selected.is_empty() {
                    self.catalog.status = "Select one or more items to delete.".into();
                } else {
                    let paths: Vec<String> = self
                        .catalog
                        .fm_selected
                        .iter()
                        .filter(|p| {
                            !crate::ha_launcher::document_store::is_protected_root_folder(p)
                        })
                        .cloned()
                        .collect();
                    if paths.is_empty() {
                        self.catalog.status =
                            "Built-in profile root folders cannot be deleted.".into();
                    } else {
                        self.catalog.fm_modal =
                            Some(crate::ha_launcher::catalog::FmModal::ConfirmDelete { paths });
                    }
                }
            }
            Some(Action::FmConfirmDelete) => {
                self.catalog.fm_confirm_delete(&self.home);
            }
            Some(Action::FmOpenDetails(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx).cloned() {
                    let game_home = self.catalog.config.game_home(&self.home);
                    match crate::ha_launcher::document_store::fm_details(
                        &self.home,
                        &game_home,
                        &entry.rel_path,
                    ) {
                        Ok(details) => {
                            self.catalog.fm_modal =
                                Some(crate::ha_launcher::catalog::FmModal::Details(details));
                        }
                        Err(e) => self.catalog.status = e,
                    }
                }
            }
            Some(Action::FmExportSingle(idx)) => {
                if let Some(entry) = self.catalog.fm_entries.get(idx).cloned() {
                    let game_home = self.catalog.config.game_home(&self.home);
                    match crate::ha_launcher::document_store::resolve_fm_path(
                        &self.home,
                        &game_home,
                        &entry.rel_path,
                    ) {
                        Ok(path) => {
                            self.catalog.status = match crate::ha_launcher::documents::export_file(
                                &self.home,
                                self.catalog.config.profile,
                                &path,
                            ) {
                                Ok(msg) => msg,
                                Err(e) => e,
                            };
                        }
                        Err(e) => self.catalog.status = e,
                    }
                }
            }
            Some(Action::FmExportSelected) => {
                if let Some(rel) = self.catalog.fm_selected.iter().next().cloned() {
                    let game_home = self.catalog.config.game_home(&self.home);
                    match crate::ha_launcher::document_store::resolve_fm_path(
                        &self.home, &game_home, &rel,
                    ) {
                        Ok(path) => {
                            self.catalog.status = match crate::ha_launcher::documents::export_file(
                                &self.home,
                                self.catalog.config.profile,
                                &path,
                            ) {
                                Ok(msg) => msg,
                                Err(e) => e,
                            };
                        }
                        Err(e) => self.catalog.status = e,
                    }
                } else {
                    self.catalog.status = "Select a file to export.".into();
                }
            }
            Some(Action::FmCloseModal) => {
                self.catalog.fm_modal = None;
                self.catalog.editing = None;
                crate::ha_launcher::platform::hide();
            }
            None => {}
        }
        Ok(())
    }

    fn toggle_bundled_mod(&mut self, id: &'static str) -> Result<()> {
        let game = self.catalog.config.game_home(&self.home);
        let mut list = crate::ha_launcher::client::mod_list::ModList::load(&game);
        let enabled = list.enabled.contains(id) && !list.disabled.contains(id);
        if enabled {
            list.enabled.remove(id);
            list.disabled.insert(id.into());
        } else {
            list.disabled.remove(id);
            list.enabled.insert(id.into());
        }
        std::fs::create_dir_all(&game)?;
        std::fs::write(
            game.join(crate::ha_launcher::client::mod_list::FILE),
            list.serialize(),
        )?;
        self.catalog.refresh(&self.home);
        self.catalog.status = format!(
            "Bundled {id} {}. Applies on Play; settings are in Options > Mods.",
            if enabled {
                "disabled"
            } else {
                "installed & enabled"
            }
        );
        Ok(())
    }

    fn modify_game_settings(
        &mut self,
        f: impl FnOnce(&mut crate::ha_launcher::client::settings::Settings),
    ) {
        self.catalog.config.update_game_settings(&self.home, f);
    }

    fn modify_touch_settings(
        &mut self,
        f: impl FnOnce(&mut crate::ha_launcher::client::touch::Settings),
    ) {
        let game_home = self.catalog.config.game_home(&self.home);
        let _ = std::fs::create_dir_all(&game_home);
        let mut t = crate::ha_launcher::client::touch::Settings::load_from(
            &game_home.join("horizon-touch.json"),
        );
        f(&mut t);
        if !t.is_default_preset() {
            let _ = t.save_replace_preset(&game_home);
        } else {
            let _ = t.save_to(&game_home.join("horizon-touch.json"));
        }
    }

    fn apply_slider_fraction(&mut self, action: Action, frac: f32) {
        let t = frac.clamp(0.0, 1.0);
        match action {
            Action::RenderScaleDelta(_) => {
                self.modify_game_settings(|s| {
                    s.horizon.resolution_scale = 25 + (t * 35.0).round() as u32 * 5
                });
            }
            Action::DisplayMarginDelta(option, _) => {
                self.modify_game_settings(|s| {
                    option.set(s, (t * option.max() as f32).round() as i32)
                });
            }
            Action::RenderDistDelta(_) => {
                let rd = (2.0 + t * 30.0).round() as i32;
                self.modify_game_settings(|s| s.render_distance = rd.clamp(2, 32));
            }
            Action::SimDistDelta(_) => {
                let sd = (5.0 + t * 27.0).round() as i32;
                self.modify_game_settings(|s| s.simulation_distance = sd.clamp(5, 32));
            }
            Action::FovDelta(_) => {
                let fov = (30.0 + t * 80.0).round();
                self.modify_game_settings(|s| s.fov = fov.clamp(30.0, 110.0));
            }
            Action::TouchSensDelta(_) => {
                let v = ((0.10 + t * 2.90) * 100.0).round() / 100.0;
                self.modify_touch_settings(|ts| ts.sensitivity = v.clamp(0.10, 3.0));
            }
            Action::MouseSensDelta(_) => {
                let v = ((0.05 + t * 0.95) * 100.0).round() / 100.0;
                self.modify_game_settings(|s| s.sensitivity = v.clamp(0.05, 1.0));
            }
            Action::ButtonScaleDelta(_) => {
                let v = ((0.60 + t * 1.00) * 100.0).round() / 100.0;
                self.modify_touch_settings(|ts| ts.button_scale = v.clamp(0.60, 1.60));
            }
            Action::PointerSizeDelta(_) => {
                let v = ((0.50 + t * 1.50) * 100.0).round() / 100.0;
                self.modify_touch_settings(|ts| {
                    ts.virtual_mouse_pointer_scale = v.clamp(0.50, 2.0)
                });
            }
            Action::GyroSensDelta(_) => {
                let v = ((0.10 + t * 2.90) * 100.0).round() / 100.0;
                self.modify_touch_settings(|ts| ts.gyro_sensitivity = v.clamp(0.10, 3.0));
            }
            _ => {}
        }
    }

    pub(super) fn ui_density(&self) -> f32 {
        let (Some(r), Some(gui)) = (&self.renderer, &self.gui) else {
            return 1.0;
        };
        let mut batch = HudBatch::scratch([r.config.width, r.config.height]);
        Ui::mobile(&gui.atlas, &mut batch, (0.0, 0.0)).density
    }

    pub(super) fn touch_event(&mut self, events: &ActiveEventLoop, t: Touch) -> Result<()> {
        self.focus = None;
        self.pending_focus = None;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        self.cursor = (t.location.x, t.location.y);

        // Route all touches in the MCPE + GoyControl Editor through touch_hud_editor
        // and persist changes directly to the active profile's game_home.
        if self.control_editor.is_some() {
            let (rw, rh) = self.renderer.as_ref().map_or((1920, 1080), |r| {
                (r.config.width.max(1), r.config.height.max(1))
            });
            let game_home = self.catalog.config.game_home(&self.home);
            let prev_cwd = std::env::current_dir().ok();
            let _ = std::env::set_current_dir(&game_home);
            if let (Some(tc), Some(gui)) = (&mut self.control_editor, &self.gui) {
                tc.viewport(rw, rh);
                let mut b = HudBatch::scratch([rw, rh]);
                let norm = [
                    (t.location.x as f32 / rw as f32).clamp(0.0, 1.0),
                    (t.location.y as f32 / rh as f32).clamp(0.0, 1.0),
                ];
                let ended = matches!(t.phase, TouchPhase::Ended | TouchPhase::Cancelled);
                let closed = crate::ha_launcher::client::touch_ui::touch_hud_editor(
                    tc,
                    &mut b,
                    &gui.atlas,
                    t.id,
                    norm,
                    t.phase == TouchPhase::Started,
                    ended,
                );
                if let Some(ed) = &mut tc.editor
                    && std::mem::take(&mut ed.keyboard_request)
                {
                    let text = if ed.editing_save_desc {
                        ed.save_desc_input.clone()
                    } else {
                        ed.save_name_input.clone()
                    };
                    crate::ha_launcher::platform::show(&text);
                }
                if ended || closed {
                    let _ = tc.settings.save_to(&game_home.join("horizon-touch.json"));
                }
                if closed || tc.editor.is_none() {
                    self.catalog.status = format!(
                        "Saved {} preset '{}' (controls/{}/{}.json).",
                        tc.settings.control_style.label(),
                        tc.settings.preset_name,
                        tc.settings.control_style.storage_subdir(),
                        tc.settings.preset_id
                    );
                    self.control_editor = None;
                }
            }
            if let Some(prev) = prev_cwd {
                let _ = std::env::set_current_dir(prev);
            }
            return Ok(());
        }

        let density = self.ui_density();
        let insets_dp = safe_insets_dp(density);
        let px = t.location.x as f32 / density - insets_dp[0];
        let py = t.location.y as f32 / density - insets_dp[1];
        match t.phase {
            TouchPhase::Started => {
                let hit_slider = SLIDER_TRACK_TARGETS.with(|list| {
                    list.borrow()
                        .iter()
                        .rev()
                        .find(|([x, y, w, h], _, _, _)| {
                            (*x..*x + *w).contains(&px) && (*y..*y + *h).contains(&py)
                        })
                        .map(|(_, action, bar_x, bar_w)| (*action, *bar_x, *bar_w))
                });
                if let Some((action, bar_x, bar_w)) = hit_slider {
                    ACTIVE_SLIDER_DRAG.with(|c| c.set(Some((action, bar_x, bar_w))));
                    self.drag = None;
                    let frac = ((px - bar_x) / bar_w.max(1.0)).clamp(0.0, 1.0);
                    self.apply_slider_fraction(action, frac);
                } else {
                    ACTIVE_SLIDER_DRAG.with(|c| c.set(None));
                    self.drag = Some(super::gesture::Drag::new(t.location.x, t.location.y));
                }
            }
            TouchPhase::Moved => {
                if let Some((action, bar_x, bar_w)) = ACTIVE_SLIDER_DRAG.with(|c| c.get()) {
                    let frac = ((px - bar_x) / bar_w.max(1.0)).clamp(0.0, 1.0);
                    self.apply_slider_fraction(action, frac);
                } else {
                    let density_f64 = density as f64;
                    if let Some(drag) = &mut self.drag {
                        let delta = drag.update(t.location.x, t.location.y, density_f64);
                        if drag.moved {
                            if let Some(chooser) = &mut self.chooser {
                                chooser.scroll = (chooser.scroll + delta).max(0.0);
                            } else if let Some(modal) = &mut self.catalog.project_modal {
                                modal.scroll = (modal.scroll + delta).max(0.0);
                            } else if self.list_view.is_some_and(|view| {
                                drag.origin_y() / density_f64 - insets_dp[1] as f64 >= view[0] as f64
                            }) {
                                self.catalog.scroll = (self.catalog.scroll + delta).max(0.0);
                            }
                        }
                    }
                }
            }
            TouchPhase::Ended => {
                if ACTIVE_SLIDER_DRAG.with(|c| c.take()).is_some() {
                    self.drag = None;
                } else if self.drag.take().is_some_and(|drag| !drag.moved) {
                    self.activate(events)?;
                }
            }
            TouchPhase::Cancelled => {
                ACTIVE_SLIDER_DRAG.with(|c| c.set(None));
                self.drag = None;
            }
        }
        Ok(())
    }
    pub(super) fn type_key(&mut self, key: KeyEvent) {
        if key.physical_key == PhysicalKey::Code(KeyCode::Escape)
            || key.logical_key
                == winit::keyboard::Key::Named(winit::keyboard::NamedKey::BrowserBack)
        {
            if !key.repeat {
                self.request_back();
            }
            return;
        }
        let editor_typing = self
            .control_editor
            .as_ref()
            .and_then(|tc| tc.editor.as_ref())
            .is_some_and(|ed| ed.save_dialog_open);
        if self.catalog.editing.is_none() && !editor_typing {
            return;
        }
        let out = match key.physical_key {
            PhysicalKey::Code(KeyCode::Backspace) => Some(Output::Backspace),
            PhysicalKey::Code(KeyCode::Enter) => {
                crate::ha_launcher::platform::hide();
                Some(Output::Enter)
            }
            _ => key.text.map(|s| Output::Text(s.into())),
        };
        if let Some(out) = out {
            self.edit_text(out);
        }
    }
}

fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn wrap_text_lines(ui: &Ui, face: Face, size: f32, text: &str, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if lines.last().is_some_and(|l: &String| !l.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if ui.measure(face, size, &candidate) <= max_w || current.is_empty() {
                current = candidate;
            } else {
                lines.push(current);
                current = word.to_owned();
            }
            if lines.len() >= 16 {
                break;
            }
        }
        if !current.is_empty() && lines.len() < 16 {
            lines.push(current);
        }
        if lines.len() >= 16 {
            break;
        }
    }
    if lines.is_empty() {
        lines.push("No additional description available.".into());
    }
    lines
}
