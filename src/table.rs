use pulse_ui::{
    BODY, CAPTION, CONTROL, Palette, RADIUS, badge, bold, bytes, card, egui::*, glyph_button,
    small, symbol, text as paint_text,
};

use crate::browser::{Browser, Column, Entry, Kind};

const HEIGHT: f32 = 38.;
const COLUMNS: [(Column, &str, f32); 4] = [
    (Column::Name, "Name", 0.43),
    (Column::Type, "Type", 0.15),
    (Column::Size, "Size", 0.16),
    (Column::Modified, "Modified", 0.26),
];

#[derive(Clone, Copy)]
pub enum Action {
    Open,
    Copy,
    Reveal,
}

#[derive(Default)]
pub struct Table {
    pub focus: bool,
    pub scroll_to: Option<usize>,
}

pub fn focus_edit(output: &mut text_edit::TextEditOutput) {
    output.response.request_focus();
    output
        .state
        .cursor
        .set_char_range(Some(text::CCursorRange::select_all(&output.galley)));
    output
        .state
        .clone()
        .store(&output.response.ctx, output.response.id);
}

impl Table {
    pub fn show(&mut self, ui: &mut Ui, t: Palette, browser: &mut Browser) -> Option<Action> {
        self.filters(ui, t, browser);
        if browser.listing.truncated || browser.listing.skipped > 0 {
            let mut note = Vec::new();
            if browser.listing.truncated {
                note.push("Only the first 10,000 directory entries were read.".to_owned());
            }
            if browser.listing.skipped > 0 {
                note.push(format!(
                    "{} unreadable or unsupported items skipped.",
                    browser.listing.skipped
                ));
            }
            ui.label(
                RichText::new(note.join("  "))
                    .color(t.warning)
                    .size(CAPTION),
            );
        }

        let mut action = None;
        card(t).inner_margin(7).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                let width = ui.available_width();
                for (column, title, fraction) in COLUMNS {
                    let sorted = browser.column == column;
                    let label = match (sorted, browser.descending) {
                        (true, true) => format!("{title}  ↓"),
                        (true, false) => format!("{title}  ↑"),
                        _ => title.to_owned(),
                    };
                    let button =
                        Button::new(RichText::new(label).font(bold(CAPTION)).color(if sorted {
                            t.accent
                        } else {
                            t.sub
                        }))
                        .frame(false)
                        .truncate();
                    if ui
                        .add_sized([width * fraction, 32.], button)
                        .on_hover_text(format!("Sort by {title}"))
                        .clicked()
                    {
                        browser.sort(column);
                        self.scroll_to = Some(browser.selected_pos().unwrap_or(0));
                    }
                }
            });

            let h = (ui.available_height() - CONTROL - 16.).max(80.);
            if browser.visible.is_empty() {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), h),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.set_min_height(h);
                        ui.add_space((h * 0.3 - 10.).max(0.));
                        if !browser.filter.is_empty() || browser.folders_only {
                            ui.label("No items match the current filter.");
                            if ui.button("Clear filters").clicked() {
                                browser.filter.clear();
                                browser.folders_only = false;
                                browser.rebuild();
                                self.scroll_to = Some(0);
                            }
                        } else if browser.listing.skipped > 0 {
                            ui.label("No supported entries to display.");
                        } else {
                            ui.label("This folder is empty.");
                        }
                    },
                );
                return;
            }
            let mut scroll = ScrollArea::vertical()
                .id_salt("files")
                .auto_shrink([false, false])
                .max_height(h);
            if let Some(row) = self.scroll_to.take() {
                let offset = row as f32 * (HEIGHT + ui.spacing().item_spacing.y) - h * 0.4;
                scroll = scroll.vertical_scroll_offset(offset.max(0.));
            }
            scroll.show_rows(ui, HEIGHT, browser.visible.len(), |ui, range| {
                for pos in range {
                    let index = browser.visible[pos];
                    let entry = &browser.listing.entries[index];
                    let response = row(ui, t, entry, browser.selected == Some(index));
                    let enter = response.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if response.clicked()
                        || response.secondary_clicked()
                        || response.double_clicked()
                        || enter
                    {
                        browser.selected = Some(index);
                        response.surrender_focus();
                    }
                    if (response.double_clicked() || enter) && entry.kind == Kind::Folder {
                        action = Some(Action::Open);
                    }
                    response.context_menu(|ui| {
                        browser.selected = Some(index);
                        if entry.kind == Kind::Folder && ui.button("Open folder").clicked() {
                            action = Some(Action::Open);
                            ui.close();
                        }
                        if ui.button("Copy path").clicked() {
                            action = Some(Action::Copy);
                            ui.close();
                        }
                        if entry.kind != Kind::Link && ui.button("Show in Explorer").clicked() {
                            action = Some(Action::Reveal);
                            ui.close();
                        }
                    });
                }
            });
        });
        ui.horizontal(|ui| {
            let selection = browser.selection();
            let detail = match selection {
                Some(row) if row.kind == Kind::Link => format!("{}  ·  Link (copy only)", row.name),
                Some(row) if row.size.is_some() => {
                    format!("{} bytes  ·  {}", row.size.unwrap(), row.name)
                }
                Some(row) => row.name.clone(),
                None => format!(
                    "{} items  ·  {} in files",
                    browser.visible.len(),
                    bytes(browser.visible_bytes)
                ),
            };
            let label = Label::new(small(t, &detail)).truncate().halign(Align::Min);
            ui.add_sized([(ui.available_width() - 355.).max(40.), CONTROL], label)
                .on_hover_text(detail);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        selection.is_some_and(|s| s.kind != Kind::Link),
                        Button::new("Show in Explorer"),
                    )
                    .on_hover_text("Select this item in Windows File Explorer without opening it")
                    .clicked()
                {
                    action = Some(Action::Reveal);
                }
                if ui
                    .button(if selection.is_some() {
                        "Copy path"
                    } else {
                        "Copy folder"
                    })
                    .on_hover_text("Copy path  (Ctrl+C)")
                    .clicked()
                {
                    action = Some(Action::Copy);
                }
                if ui
                    .add_enabled(
                        selection.is_some_and(|s| s.kind == Kind::Folder),
                        Button::new("Open"),
                    )
                    .on_hover_text("Open selected folder  (Enter)")
                    .clicked()
                {
                    action = Some(Action::Open);
                }
            });
        });
        action
    }

    fn filters(&mut self, ui: &mut Ui, t: Palette, browser: &mut Browser) {
        ui.horizontal(|ui| {
            let mut query = TextEdit::singleline(&mut browser.filter)
                .id(Id::new("filter"))
                .desired_width((ui.available_width() - 340.).max(120.))
                .hint_text("Filter names  ·  Ctrl+F")
                .char_limit(255)
                .margin(Margin::symmetric(10, 7))
                .min_size(vec2(0., CONTROL))
                .show(ui);
            if std::mem::take(&mut self.focus) {
                focus_edit(&mut query);
            }
            let clear = glyph_button(ui, "\u{e711}", "Clear name filter").clicked()
                || (query.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)));
            if clear {
                browser.filter.clear();
            }
            let toggle = ui.checkbox(&mut browser.folders_only, "Folders only");
            if clear || query.response.changed() || toggle.changed() {
                browser.rebuild();
                self.scroll_to = Some(0);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(
                    ui,
                    t,
                    &format!(
                        "{} of {}",
                        browser.visible.len(),
                        browser.listing.entries.len()
                    ),
                );
            });
        });
    }
}

fn row(ui: &mut Ui, t: Palette, entry: &Entry, selected: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            &entry.name,
        )
    });
    let color = if selected {
        t.hover
    } else if response.hovered() || response.has_focus() {
        t.surface
    } else {
        t.panel
    };
    ui.painter().rect_filled(rect, RADIUS, color);
    if selected || response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            RADIUS,
            Stroke::new(1_f32, t.accent),
            StrokeKind::Inside,
        );
    }
    let (glyph, color) = match entry.kind {
        Kind::Folder => ("\u{e8b7}", t.warning),
        Kind::File => ("\u{e8a5}", t.sub),
        Kind::Link => ("\u{e71b}", t.sub),
    };
    ui.painter().text(
        pos2(rect.left() + 20., rect.center().y),
        Align2::CENTER_CENTER,
        glyph,
        symbol(17.),
        color,
    );
    let size = entry.size.map(bytes).unwrap_or_else(|| "—".to_owned());
    let modified = entry.date_label();
    let mut x = rect.left();
    for (column, _, part) in COLUMNS {
        let width = rect.width() * part;
        let mut cell =
            Rect::from_min_size(pos2(x, rect.top()), vec2(width, HEIGHT)).shrink2(vec2(6., 0.));
        let (value, align, font) = match column {
            Column::Name => {
                cell.min.x += 30.;
                (entry.name.as_str(), Align::Min, bold(BODY))
            }
            Column::Type => (
                entry.kind_label(),
                Align::Center,
                FontId::proportional(CAPTION),
            ),
            Column::Size => (size.as_str(), Align::Max, FontId::proportional(CAPTION)),
            Column::Modified => (
                modified.as_str(),
                Align::Center,
                FontId::proportional(CAPTION),
            ),
        };
        let color = if column == Column::Name {
            if selected { t.accent } else { t.ink }
        } else {
            t.sub
        };
        paint_text(ui, cell, value, font, color, align);
        x += width;
    }
    let hint = match entry.kind {
        Kind::Folder => format!("{}\nDouble-click to browse", entry.name),
        Kind::Link => format!("{}\nReparse point · Copy path only", entry.name),
        Kind::File => format!(
            "{}\n{} bytes · {modified}",
            entry.name,
            entry.size.unwrap_or_default()
        ),
    };
    response
        .on_hover_text(hint)
        .on_hover_cursor(CursorIcon::PointingHand)
}
