#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;
mod location;
mod table;
mod worker;

use std::time::Duration;

use browser::{Browser, Kind, Travel};
use location::{FAVORITE_LIMIT, Favorites, Location, PATH_LIMIT};
use pulse_ui::{
    BODY, CAPTION, CONTROL, Palette, Shell, badge, body, bold, card, dialog, dropped, eframe,
    egui::*, glyph_button, header, panel, primary, section, small, symbol,
};
use table::{Action, Table, focus_edit};
use worker::{Answer, Drive, Jobs, Request, TIMEOUT};

const BROWSE: usize = 0;
const FAVORITES: usize = 1;
const MAPPED: usize = 2;
const GUIDE: usize = 3;

fn main() {
    pulse_ui::run("LocalNetworkExplorer", |_, shell| Explorer::new(shell));
}

enum Prompt {
    Add { text: String, focus: bool },
    Remove(Location),
}

struct Failure {
    message: &'static str,
    retry: Option<Request>,
}

struct Explorer {
    shell: Shell,
    page: usize,
    browser: Browser,
    table: Table,
    address: String,
    focus_address: bool,
    jobs: Jobs,
    problem: Option<Failure>,
    drives: Option<Vec<Drive>>,
    favorites: Favorites,
    prompt: Option<Prompt>,
    prompt_error: Option<&'static str>,
}

impl Explorer {
    fn new(shell: Shell) -> Self {
        let favorites = Favorites::load(&shell.dir);
        Self {
            shell,
            page: BROWSE,
            browser: Browser::default(),
            table: Table::default(),
            address: String::new(),
            focus_address: true,
            jobs: Jobs::default(),
            problem: None,
            drives: None,
            favorites,
            prompt: None,
            prompt_error: None,
        }
    }

    fn restore_address(&mut self) {
        self.address = self
            .browser
            .current
            .as_ref()
            .map(|l| l.as_str().to_owned())
            .unwrap_or_default();
    }

    fn cancel(&mut self) {
        if let Some(request) = self.jobs.cancel() {
            if matches!(request, Request::Open(_, _)) {
                self.restore_address();
            }
            self.shell
                .notice("Request canceled. Windows may still be finishing it.");
        }
    }

    fn switch(&mut self, page: usize) {
        if page != self.page {
            self.cancel();
            if self.problem.take().is_some() {
                self.restore_address();
            }
            self.page = page;
            self.focus_address = page == BROWSE && self.browser.current.is_none();
        }
    }

    fn start(&mut self, request: Request) {
        self.switch(if matches!(request, Request::Drives) {
            MAPPED
        } else {
            BROWSE
        });
        if let Request::Open(location, _) = &request {
            self.address = location.as_str().to_owned();
            self.focus_address = false;
        }
        self.problem = self
            .jobs
            .start(request.clone())
            .err()
            .map(|message| Failure {
                message,
                retry: Some(request),
            });
    }

    fn visit(&mut self, path: &str) {
        match Location::parse(path) {
            Ok(location) => self.start(Request::Open(location, Travel::Visit)),
            Err(message) => {
                self.problem = Some(Failure {
                    message,
                    retry: None,
                });
                self.focus_address = true;
            }
        }
    }

    fn travel(&mut self, direction: Travel) {
        if let Some(location) = self.browser.destination(direction) {
            self.start(Request::Open(location, direction));
        }
    }

    fn poll(&mut self) {
        if let Some((request, result)) = self.jobs.poll() {
            match (request, result) {
                (Request::Open(folder, travel), Ok(Answer::Listing(listing))) => {
                    self.address = folder.as_str().to_owned();
                    self.browser.commit(folder, travel, listing);
                    self.table.scroll_to = Some(self.browser.selected_pos().unwrap_or(0));
                }
                (Request::Drives, Ok(Answer::Drives(drives))) => self.drives = Some(drives),
                (Request::Reveal(_), Ok(Answer::Revealed)) => {
                    self.shell.notice("Selection sent to File Explorer.")
                }
                (request, Err(message)) => {
                    self.problem = Some(Failure {
                        message,
                        retry: Some(request),
                    })
                }
                _ => self
                    .shell
                    .notice("Unexpected folder response. Please retry."),
            }
        }
    }

    fn copy(&mut self, ctx: &Context, path: &Location) {
        ctx.copy_text(path.as_str().to_owned());
        self.shell.notice("Path copied.");
    }

    fn action(&mut self, ctx: &Context, action: Action) {
        let selection = self.browser.selected_path();
        let kind = self.browser.selection().map(|row| row.kind);
        match action {
            Action::Copy => {
                if let Some(path) = selection.or_else(|| self.browser.current.clone()) {
                    self.copy(ctx, &path);
                }
            }
            Action::Open if kind == Some(Kind::Folder) => {
                if let Some(folder) = selection {
                    self.start(Request::Open(folder, Travel::Visit));
                }
            }
            Action::Reveal if kind != Some(Kind::Link) => {
                if let Some(path) = selection {
                    self.start(Request::Reveal(path));
                }
            }
            _ => {}
        }
    }

    fn favorite(&mut self, path: Location) {
        if self.favorites.contains(&path) {
            self.prompt = Some(Prompt::Remove(path));
        } else {
            match self.favorites.set(&self.shell.dir, path, true) {
                Ok(()) => self.shell.notice("Added to Favorites."),
                Err(message) => self.shell.notice(message),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.prompt.is_some() || Popup::is_any_open(ctx) {
            return;
        }
        let pressed = |mods, key| ctx.input_mut(|i| i.consume_key(mods, key));
        if self.jobs.active.is_some() {
            if pressed(Modifiers::NONE, Key::Escape) {
                self.cancel();
            }
            return;
        }
        if pressed(Modifiers::CTRL, Key::L) {
            self.switch(BROWSE);
            self.focus_address = true;
            return;
        }
        if self.page == MAPPED && pressed(Modifiers::NONE, Key::F5) {
            self.start(Request::Drives);
            return;
        }
        if self.page != BROWSE {
            return;
        }
        if self.problem.is_some() && pressed(Modifiers::NONE, Key::Escape) {
            self.problem = None;
            self.restore_address();
            return;
        }
        if self.problem.is_some() {
            return;
        }
        for (key, travel) in [
            (Key::ArrowLeft, Travel::Back),
            (Key::ArrowRight, Travel::Forward),
            (Key::ArrowUp, Travel::Up),
        ] {
            if pressed(Modifiers::ALT, key) {
                self.travel(travel);
                return;
            }
        }
        if pressed(Modifiers::NONE, Key::F5) {
            self.travel(Travel::Refresh);
            return;
        }
        if self.browser.current.is_none() {
            return;
        }
        if pressed(Modifiers::CTRL, Key::F) {
            self.table.focus = true;
            return;
        }
        if pressed(Modifiers::CTRL, Key::D)
            && let Some(path) = self.browser.current.clone()
        {
            self.favorite(path);
            return;
        }
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::C)
            && let Some(path) = self.browser.current.clone()
        {
            self.copy(ctx, &path);
            return;
        }
        let focused = ctx.memory(|m| m.focused());
        if focused == Some(Id::new("address")) || focused == Some(Id::new("filter")) {
            return;
        }
        if pressed(Modifiers::CTRL, Key::C)
            || ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)))
        {
            self.action(ctx, Action::Copy);
        } else if pressed(Modifiers::NONE, Key::Escape) {
            self.browser.selected = None;
        } else if focused.is_none() && pressed(Modifiers::NONE, Key::Enter) {
            self.action(ctx, Action::Open);
        }
        if focused.is_none() {
            for (key, delta) in [
                (Key::ArrowDown, 1),
                (Key::ArrowUp, -1),
                (Key::PageDown, 8),
                (Key::PageUp, -8),
            ] {
                if pressed(Modifiers::NONE, key) {
                    self.table.scroll_to = self.browser.step(delta);
                }
            }
        }
    }

    fn dropped(&mut self, ctx: &Context) {
        if self.prompt.is_some() || self.jobs.active.is_some() {
            return;
        }
        let paths = dropped(ctx);
        if paths.is_empty() {
            return;
        }
        if let [path] = &paths[..]
            && let Some(path) = path.to_str()
            && let Ok(location) = Location::parse(path)
        {
            self.switch(BROWSE);
            self.address = location.as_str().to_owned();
            self.focus_address = true;
            self.problem = None;
            self.browser.selected = None;
            self.shell
                .notice("Address filled in. Choose Go to browse the dropped folder.");
        } else {
            self.shell
                .notice("Drop one shared folder or mapped drive at a time.");
        }
    }

    fn address_bar(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let mut navigate = None;
        let mut go = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            for (direction, icon, label) in [
                (Travel::Back, "\u{e72b}", "Back  (Alt+Left)"),
                (Travel::Forward, "\u{e72a}", "Forward  (Alt+Right)"),
                (Travel::Up, "\u{e74a}", "Parent folder  (Alt+Up)"),
                (Travel::Refresh, "\u{e72c}", "Refresh folder  (F5)"),
            ] {
                let can = self.browser.destination(direction).is_some();
                if ui
                    .add_enabled_ui(can, |ui| glyph_button(ui, icon, label))
                    .inner
                    .clicked()
                {
                    navigate = Some(direction);
                }
            }
            let mut edit = TextEdit::singleline(&mut self.address)
                .id(Id::new("address"))
                .hint_text(r"\\server\share\folder  or  Z:\")
                .char_limit(PATH_LIMIT + 1)
                .desired_width((ui.available_width() - 125.).max(150.))
                .margin(Margin::symmetric(10, 7))
                .min_size(vec2(0., CONTROL))
                .show(ui);
            if std::mem::take(&mut self.focus_address) {
                focus_edit(&mut edit);
            }
            if edit.response.lost_focus() {
                go = ui.input(|i| i.key_pressed(Key::Enter));
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.restore_address();
                }
            }
            go |= primary(ui, t, "Go")
                .on_hover_text("Open this folder  (Enter)")
                .clicked();
            let folder = self.browser.current.as_ref();
            let saved = folder.is_some_and(|path| self.favorites.contains(path));
            let star = if saved { "\u{e735}" } else { "\u{e734}" };
            let tooltip = if saved {
                "Remove open folder from Favorites  (Ctrl+D)"
            } else {
                "Favorite the open folder  (Ctrl+D)"
            };
            let clicked = ui
                .add_enabled_ui(folder.is_some(), |ui| glyph_button(ui, star, tooltip))
                .inner
                .clicked();
            if clicked && let Some(path) = folder.cloned() {
                self.favorite(path);
            }
        });
        if let Some(direction) = navigate {
            self.travel(direction);
        } else if go {
            self.visit(&self.address.clone());
        }
    }

    fn browse(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        self.address_bar(ui);
        if self.jobs.active.is_some() {
            return;
        }
        if self.problem.is_some() {
            self.failure(ui);
            return;
        }
        if let Some(current) = &self.browser.current {
            if let Some(path) = crumbs(ui, t, current) {
                self.visit(&path);
                return;
            }
            if let Some(action) = self.table.show(ui, t, &mut self.browser) {
                self.action(ui.ctx(), action);
            }
        } else {
            ScrollArea::vertical().id_salt("home").show(ui, |ui| {
                panel(ui, t, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(8.);
                        ui.label(RichText::new("\u{e8b7}").font(symbol(33.)).color(t.accent));
                        ui.label(section("Open a folder you know"));
                        ui.add(Label::new(r"Enter a full path like \\server\share or Z:\Projects, then choose Go.").wrap());
                        ui.add(Label::new(small(t, "You can also drop a folder to fill in the address without connecting.")).wrap());
                        ui.add_space(8.);
                    });
                });
                ui.label(small(t, "No automatic connections or network discovery. Open only trusted paths: Windows may authenticate with your current account."));
                if !self.favorites.items.is_empty() {
                    ui.label(section("Favorites"));
                    for path in self.favorites.items.iter().take(4).cloned().collect::<Vec<_>>() {
                        if pulse_ui::item(ui, t, path.label(), path.as_str(), false).on_hover_text(path.as_str()).clicked() {
                            self.start(Request::Open(path, Travel::Visit));
                        }
                    }
                }
            });
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        let Some(job) = self.jobs.active.as_ref() else {
            return;
        };
        let t = self.shell.t;
        let (title, detail) = match &job.request {
            Request::Open(path, _) => ("Opening shared folder", path.as_str()),
            Request::Reveal(path) => ("Selecting in File Explorer", path.as_str()),
            Request::Drives => (
                "Reading drive mappings",
                "Only drive letters assigned by Windows",
            ),
        };
        let elapsed = job.elapsed().as_secs_f32();
        let progress = if matches!(job.request, Request::Open(_, _)) {
            format!("{} entries read  ·  ", job.count())
        } else {
            String::new()
        };
        let cancel = panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(section(title));
            });
            ui.add(Label::new(detail).truncate()).on_hover_text(detail);
            ui.horizontal(|ui| {
                ui.label(small(
                    t,
                    format!(
                        "{progress}{elapsed:.1} s  ·  Timeout {} s",
                        TIMEOUT.as_secs()
                    ),
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.button("Cancel").on_hover_text("Esc").clicked()
                })
                .inner
            })
            .inner
        });
        if cancel {
            self.cancel();
        }
    }

    fn failure(&mut self, ui: &mut Ui) {
        let Some(failure) = self.problem.as_ref() else {
            return;
        };
        let t = self.shell.t;
        let mut dismiss = false;
        let mut retry = None;
        panel(ui, t, |ui| {
            ui.label(section("Couldn’t complete the request").color(t.danger));
            if let Some(Request::Open(target, _) | Request::Reveal(target)) = &failure.retry {
                ui.add(Label::new(small(t, target.as_str())).truncate())
                    .on_hover_text(target.as_str());
            }
            ui.label(failure.message);
            ui.horizontal(|ui| {
                if let Some(request) = &failure.retry
                    && primary(ui, t, "Retry").clicked()
                {
                    retry = Some(request.clone());
                }
                if ui
                    .button(if self.browser.current.is_some() && self.page == BROWSE {
                        "Return to open folder"
                    } else {
                        "Dismiss"
                    })
                    .clicked()
                {
                    dismiss = true;
                }
            });
        });
        if dismiss {
            self.problem = None;
            self.restore_address();
        } else if let Some(request) = retry {
            self.start(request);
        }
    }

    fn favorite_list(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        if let Some(reason) = self.favorites.problem {
            panel(ui, t, |ui| {
                ui.colored_label(t.danger, reason);
                ui.label(small(t, self.shell.dir.to_string_lossy()));
                if ui.button("Reload favorites").clicked() {
                    self.favorites = Favorites::load(&self.shell.dir);
                }
            });
            return;
        }
        ui.label(small(
            t,
            "Only paths are saved on this PC. Adding a favorite does not check or open it.",
        ));
        if self.favorites.items.is_empty() {
            pulse_ui::empty(
                ui,
                t,
                "\u{e734}",
                "Keep important folders close",
                "Use Add address, or choose the star next to an open folder.",
            );
        }
        ScrollArea::vertical().id_salt("favorites").show(ui, |ui| {
            for index in 0..self.favorites.items.len() {
                let path = self.favorites.items[index].clone();
                self.place_row(ui, path.clone(), path.as_str(), true, true);
            }
        });
    }

    fn drive_list(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        if self.problem.is_some() {
            self.failure(ui);
            return;
        }
        ui.label(small(t, "Uses Windows’ assigned drive letters. Listing mappings does not browse their contents or look for servers."));
        let Some(drives) = self.drives.as_ref() else {
            pulse_ui::empty(
                ui,
                t,
                "\u{eda2}",
                "See this PC’s mapped drives",
                "Choose List drives to ask Windows for existing network drive mappings. Nothing is queried on startup.",
            );
            return;
        };
        if drives.is_empty() {
            pulse_ui::empty(
                ui,
                t,
                "\u{eda2}",
                "No mapped drives reported",
                r"Enter a path like \\server\share in Browse, or map a drive in Windows and refresh this list.",
            );
        }
        let count = drives.len();
        ScrollArea::vertical().id_salt("drives").show(ui, |ui| {
            for index in 0..count {
                let drive = &self.drives.as_ref().unwrap()[index];
                let path = drive.root.clone();
                let connected = drive.remote.is_some();
                let detail = drive
                    .remote
                    .clone()
                    .unwrap_or_else(|| "Disconnected · Reconnect in Windows, then refresh".into());
                self.place_row(ui, path, &detail, connected, false);
            }
        });
    }

    fn place_row(
        &mut self,
        ui: &mut Ui,
        path: Location,
        detail: &str,
        can_open: bool,
        favorite: bool,
    ) {
        let t = self.shell.t;
        card(t).inner_margin(8).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 185.).max(130.);
                ui.allocate_ui_with_layout(vec2(width, 55.), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 4.;
                    ui.add(Label::new(RichText::new(path.label()).font(bold(BODY))).truncate())
                        .on_hover_text(path.as_str());
                    ui.add(Label::new(small(t, detail)).truncate())
                        .on_hover_text(detail);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (icon, hint) = if favorite {
                        ("\u{e74d}", "Remove from Favorites")
                    } else if self.favorites.contains(&path) {
                        ("\u{e735}", "Remove from Favorites")
                    } else {
                        ("\u{e734}", "Add to Favorites")
                    };
                    if glyph_button(ui, icon, hint).clicked() {
                        self.favorite(path.clone());
                    }
                    if glyph_button(ui, "\u{e8c8}", "Copy path").clicked() {
                        self.copy(ui.ctx(), &path);
                    }
                    if ui.add_enabled(can_open, Button::new("Open")).clicked() {
                        self.start(Request::Open(path, Travel::Visit));
                    }
                });
            });
        });
    }

    fn favorite_prompt(&mut self, ctx: &Context) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let t = self.shell.t;
        let adding = matches!(prompt, Prompt::Add { .. });
        let title = if adding {
            "Add a favorite"
        } else {
            "Remove from Favorites?"
        };
        let mut save = false;
        let close = dialog(ctx, t, title, |ui| {
            match prompt {
                Prompt::Add { text, focus } => {
                    ui.label(small(
                        t,
                        "Enter a mapped drive or full shared folder path. It won’t be opened.",
                    ));
                    let mut edit = TextEdit::singleline(text)
                        .hint_text(r"\\server\share\folder  or  Z:\")
                        .desired_width(f32::INFINITY)
                        .char_limit(PATH_LIMIT + 1)
                        .min_size(vec2(0., CONTROL))
                        .margin(Margin::symmetric(10, 7))
                        .show(ui);
                    if std::mem::take(focus) {
                        focus_edit(&mut edit);
                    }
                    save = edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                }
                Prompt::Remove(path) => {
                    ui.add(Label::new(path.as_str()).truncate())
                        .on_hover_text(path.as_str());
                    ui.label(small(
                        t,
                        "Only this saved shortcut is removed. The folder is unchanged.",
                    ));
                }
            }
            if let Some(reason) = self.prompt_error {
                ui.colored_label(t.danger, reason);
            }
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                save |= primary(ui, t, if adding { "Add favorite" } else { "Remove" }).clicked();
                cancel
            })
            .inner
        });
        if save {
            let parsed = match prompt {
                Prompt::Add { text, .. } => Location::parse(text),
                Prompt::Remove(path) => Ok(path.clone()),
            };
            self.prompt_error = parsed
                .and_then(|path| {
                    if adding && self.favorites.contains(&path) {
                        return Err("This folder is already in Favorites.");
                    }
                    self.favorites.set(&self.shell.dir, path, adding)
                })
                .err();
            if self.prompt_error.is_none() {
                self.prompt = None;
                self.shell.notice(if adding {
                    "Favorite saved."
                } else {
                    "Favorite removed."
                });
            }
        } else if close {
            self.prompt = None;
            self.prompt_error = None;
        }
    }
}

impl eframe::App for Explorer {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        self.shortcuts(ctx);
        self.dropped(ctx);
        let mut page = self.page;
        self.shell.nav(
            ctx,
            &mut page,
            &[
                ("\u{e8b7}", "Browse"),
                ("\u{e734}", "Favorites"),
                ("\u{eda2}", "Mapped drives"),
                ("\u{e897}", "Quick guide"),
            ],
            "Ctrl+L   Address\nCtrl+F   Filter",
        );
        self.switch(page);
        let t = self.shell.t;
        body(t).show(ctx, |ui| {
            let title = match self.page {
                FAVORITES => "Favorites",
                MAPPED => "Mapped drives",
                GUIDE => "Quick guide",
                _ => "Shared folders",
            };
            header(ui, title, |ui| {
                if self.jobs.active.is_some() {
                    badge(ui, t, "Working");
                    return;
                }
                match self.page {
                    BROWSE => {
                        if ui.button("Mapped drives").clicked() {
                            self.switch(MAPPED);
                        }
                        if ui.button("Favorites").clicked() {
                            self.switch(FAVORITES);
                        }
                    }
                    FAVORITES => {
                        if ui
                            .add_enabled_ui(self.favorites.problem.is_none(), |ui| {
                                primary(ui, t, "Add address")
                            })
                            .inner
                            .clicked()
                        {
                            self.prompt = Some(Prompt::Add {
                                text: String::new(),
                                focus: true,
                            });
                        }
                        badge(
                            ui,
                            t,
                            &format!("{} / {FAVORITE_LIMIT}", self.favorites.items.len()),
                        );
                    }
                    MAPPED => {
                        let label = if self.drives.is_some() {
                            "Refresh"
                        } else {
                            "List drives"
                        };
                        if primary(ui, t, label).on_hover_text("F5").clicked() {
                            self.start(Request::Drives);
                        }
                    }
                    _ => {}
                }
            });
            if self.jobs.active.is_some() {
                self.status(ui);
                return;
            }
            match self.page {
                FAVORITES => self.favorite_list(ui),
                MAPPED => self.drive_list(ui),
                GUIDE => guide(ui, t),
                _ => self.browse(ui),
            }
        });
        if self.jobs.active.is_some() {
            ctx.request_repaint_after(Duration::from_millis(85));
        }
        self.favorite_prompt(ctx);
        self.shell.finish(ctx);
    }
}

fn crumbs(ui: &mut Ui, t: Palette, folder: &Location) -> Option<String> {
    let mut visit = None;
    let parts = folder.crumbs();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let width = ui.available_width();
        let slots = if width < 760. { 3 } else { 4 };
        let hidden = parts.len().saturating_sub(slots);
        let count = slots.min(parts.len());
        let menu = if hidden > 0 { 68. } else { 0. };
        let limit = ((width - menu) / count as f32 - 26.).clamp(70., 260.);
        for (index, (name, path)) in parts.iter().enumerate() {
            if index == 1 && hidden > 0 {
                ui.menu_button("…", |ui| {
                    ui.set_max_width(380.);
                    ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                        for (name, path) in &parts[1..=hidden] {
                            if ui
                                .add(Button::new(*name).truncate())
                                .on_hover_text(*path)
                                .clicked()
                            {
                                visit = Some((*path).to_owned());
                                ui.close();
                            }
                        }
                    });
                });
            }
            if index > 0 && index <= hidden {
                continue;
            }
            if index > 0 {
                ui.label(RichText::new("›").color(t.sub));
            }
            let current = index + 1 == parts.len();
            let label = RichText::new(*name).font(bold(CAPTION)).color(if current {
                t.accent
            } else {
                t.ink
            });
            let button = Button::new(label).selected(current).frame(false).truncate();
            if ui
                .add_sized([limit, 32.], button)
                .on_hover_text(*path)
                .clicked()
                && !current
            {
                visit = Some((*path).to_owned());
            }
        }
    });
    visit
}

fn guide(ui: &mut Ui, t: Palette) {
    ScrollArea::vertical().id_salt("guide").show(ui, |ui| {
        for (title, text) in [
            ("Start with an exact address", r"Browse a trusted share (\\server\share) or a mapped drive (Z:\). Drop one folder to fill the address, then press Go. A server name alone isn’t enough. Mapped drives → List drives asks Windows about current drive letters only."),
            ("Browse one folder at a time", "Double-click a folder or select it and press Enter. Choose a breadcrumb to go up. Filter names in this folder, or select a column heading to sort. Folders stay first. Modified dates are local and sizes use binary units. Folder sizes aren’t calculated."),
            ("Keep control of your files", "Files are never launched. Choose Show in Explorer to select an item in Windows. Links and other reparse points in a list are copy-only. The app doesn’t map drives, store credentials, or change permissions. Only use trusted shares: Windows may authenticate automatically."),
            ("Offline or unavailable?", "Use Favorites even when offline. A folder request times out after 15 seconds. Cancel returns immediately; Windows can take longer to stop. Check the share, connection and Windows permissions, then retry. Listings cover up to 10,000 entries, without recursion."),
            ("Keyboard", "Ctrl+L  Address     Ctrl+F  Filter     Ctrl+D  Favorite open folder     Ctrl+B  Sidebar\nAlt+Left / Right / Up  Back / Forward / Parent     F5  Refresh     Esc  Cancel\n↑ / ↓  Select     Enter  Browse folder     Ctrl+C  Copy path     Ctrl+Shift+C  Copy folder"),
        ] {
            panel(ui, t, |ui| {
                ui.label(section(title));
                ui.label(text);
            });
        }
    });
}
