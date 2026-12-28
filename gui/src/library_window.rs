//! The window that shows the library, where disks and tapes are imported, inserted and managed.

use crate::emulator::Medium;
use crate::library::{Item, Kind};
use egui::accesskit::Role;
use egui::text::CCursorRange;
use egui::text_edit::TextEditOutput;
use egui::{
    pos2, vec2, Button, Frame, Key, Panel, Rect, Response, ScrollArea, Sense, Sides, StrokeKind,
    TextEdit, TextStyle, Ui, UiBuilder, Vec2, WidgetInfo,
};
use hacchi::tape::Tape;
use std::ops::Range;

/// The size of the window when it is opened for the first time, and the smallest one that it can have.
pub const SIZE: Vec2 = vec2(560.0, 420.0);
pub const MIN_SIZE: Vec2 = vec2(460.0, 240.0);

/// What the user asks for in the window.
pub enum Action {
    /// To choose files to import.
    Import,
    /// To leave out the files that are not imported yet.
    StopImport,
    /// To add a blank disk, or a blank tape of a cassette with the given minutes in its name.
    NewDisk,
    NewTape(u32),
    /// To insert an item in a drive or in the cassette recorder.
    Insert(Item, Medium),
    Rename(Item, String),
    Duplicate(Item),
    Export(Item),
    Delete(Item),
    /// To save the tape in the recorder or the disk in a drive with a label, and whether it can replace the item that
    /// has this label.
    Save(Medium, String, bool),
}

/// What the user is doing with the selected item.
enum Edit {
    /// Changing its label, of which this is the new one, and whether its field has taken the keyboard.
    Label(String, bool),
    /// Deciding whether to delete it.
    Deletion,
    /// Deciding whether what is saved replaces it.
    Replacement,
}

/// The state of the window.
#[derive(Default)]
pub struct LibraryWindow {
    /// The kind of items that are listed.
    pub kind: Kind,
    /// The drive or the recorder that the window was opened for, if any. Items are only inserted there.
    pub target: Option<Medium>,
    /// The tape or the disk that is saved, if the window was opened for this, and the label that it gets.
    saved: Option<(Medium, String)>,
    /// The words that the labels of the listed items have.
    filter: String,
    /// The label of the selected item, and whether the list has yet to scroll to it.
    selected: Option<String>,
    is_scrolling: bool,
    edit: Option<Edit>,
}

impl LibraryWindow {
    /// Returns the window in which the user chooses what to insert in a drive or in the recorder. What is there is
    /// selected.
    pub fn for_medium(target: Medium, inserted: Option<&Item>) -> Self {
        Self {
            kind: target.kind(),
            target: Some(target),
            selected: inserted.map(|item| item.label.clone()),
            is_scrolling: true,
            ..Self::default()
        }
    }

    /// Returns the window in which the user chooses the label with which the tape or a disk is saved. This can be that
    /// of an item that it replaces.
    pub fn for_saving(medium: Medium, label: String) -> Self {
        Self { kind: medium.kind(), saved: Some((medium, label)), ..Self::default() }
    }

    /// Returns what is saved, if the window was opened for this.
    pub fn saved_medium(&self) -> Option<Medium> {
        self.saved.as_ref().map(|(medium, _)| *medium)
    }

    /// Asks the user whether what is saved replaces an item.
    pub fn confirm_replacement(&mut self, item: &Item) {
        self.select(item);
        self.edit = Some(Edit::Replacement);
    }

    /// Returns the drive from which on imported disks are inserted, if the window was opened to insert something.
    pub fn first_drive(&self) -> Option<usize> {
        self.target.map(|target| match target {
            Medium::Disk(drive) => drive,
            Medium::Tape => 0,
        })
    }

    /// Lists the items of the given kind.
    fn list(&mut self, kind: Kind) {
        if self.kind != kind {
            *self = Self { kind, ..Self::default() };
        }
    }

    /// Selects an item. The search stays if it finds the item.
    pub fn select(&mut self, item: &Item) {
        self.list(item.kind);
        if !self.finds(&item.label) {
            self.filter.clear();
        }
        self.selected = Some(item.label.clone());
        self.is_scrolling = true;
        self.edit = None;
    }

    /// Lets the user change the label of the selected item.
    pub fn edit_label(&mut self) {
        self.edit = self.selected.clone().map(|label| Edit::Label(label, false));
    }

    /// Returns whether the user is changing the label of the selected item, deciding whether to delete it, or saving
    /// something.
    pub fn is_editing(&self) -> bool {
        self.edit.is_some() || self.saved.is_some()
    }

    /// Returns whether a label has all words of the search.
    fn finds(&self, label: &str) -> bool {
        let label = label.to_lowercase();
        self.filter.to_lowercase().split_whitespace().all(|word| label.contains(word))
    }

    /// Shows the window with the labels of the listed items, given a function that tells where an item is inserted, and
    /// the number of disk drives. While files are imported, it also gets the number of the current one and that of all
    /// files. Returns what the user asks for.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        labels: &[String],
        place: impl Fn(&str) -> Option<Medium>,
        drives: usize,
        progress: Option<(usize, usize)>,
    ) -> Option<Action> {
        // The keys act on the list unless something else has them.
        let has_dialog =
            !ui.is_enabled() || ui.memory(|memory| !memory.allows_interaction(ui.layer_id()));
        let has_keys = !has_dialog && ui.memory(|memory| memory.focused().is_none());
        let mut action = None;
        ui.horizontal(|ui| {
            if self.saved.is_none() {
                for (kind, name) in [(Kind::Disk, "Disks"), (Kind::Tape, "Tapes")] {
                    if ui.selectable_label(self.kind == kind, name).clicked() {
                        self.list(kind);
                    }
                }
                ui.separator();
                if ui.button("Import…").clicked() {
                    action = Some(Action::Import);
                }
                if self.kind == Kind::Tape {
                    ui.menu_button("New tape", |ui| {
                        for minutes in Tape::CASSETTES {
                            if ui.button(format!("C-{minutes}")).clicked() {
                                action = Some(Action::NewTape(minutes));
                            }
                        }
                    });
                } else if ui.button("New disk").clicked() {
                    action = Some(Action::NewDisk);
                }
            }
            let search = TextEdit::singleline(&mut self.filter).hint_text("Search");
            ui.add_sized(ui.available_size(), search);
        });
        ui.separator();

        let labels: Vec<_> = labels.iter().filter(|label| self.finds(label)).collect();
        let position = |selected: &String| labels.iter().position(|label| *label == selected);
        let mut index = self.selected.as_ref().and_then(position);
        // What the list does not show cannot be used.
        if index.is_none() {
            (self.selected, self.edit) = (None, None);
        }
        Panel::bottom("item").frame(Frame::NONE).show_separator_line(false).show(ui, |ui| {
            ui.separator();
            action = self.show_actions(ui, progress, has_dialog).or(action.take());
        });

        let drives = match self.target {
            Some(Medium::Disk(drive)) => drive..drive + 1,
            _ => 0..drives,
        };
        let first_place = match self.kind {
            Kind::Disk => Medium::Disk(drives.start),
            Kind::Tape => Medium::Tape,
        };
        if has_keys && !self.is_editing() {
            let is_pressed = |key| ui.input(|input| input.key_pressed(key));
            let next = if is_pressed(Key::ArrowDown) {
                Some(index.map_or(0, |index| index + 1))
            } else {
                index.filter(|_| is_pressed(Key::ArrowUp)).and_then(|index| index.checked_sub(1))
            };
            if let Some(next) = next.filter(|next| *next < labels.len()) {
                (index, self.is_scrolling) = (Some(next), true);
                self.selected = Some(labels[next].clone());
            }
            if let Some(label) = self.selected.clone().filter(|_| is_pressed(Key::Enter)) {
                action = Some(Action::Insert(Item { kind: self.kind, label }, first_place));
            }
        }

        let height = ui.text_style_height(&TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            height,
            labels.len(),
            |ui, rows| {
                if let Some(index) = index.filter(|_| std::mem::take(&mut self.is_scrolling)) {
                    let distance = height + ui.spacing().item_spacing.y;
                    let y = ui.max_rect().top() + (index as f32 - rows.start as f32) * distance;
                    let row = Rect::from_min_size(pos2(ui.max_rect().left(), y), vec2(1.0, height));
                    ui.scroll_to_rect(row, None);
                }
                for label in &labels[rows] {
                    let is_selected = self.selected.as_ref() == Some(label);
                    let item = Item { kind: self.kind, label: label.to_string() };
                    if is_selected && matches!(self.edit, Some(Edit::Label(..))) {
                        let label = self.show_label_field(ui, label, height, has_dialog);
                        action = label.map(|label| Action::Rename(item, label)).or(action.take());
                        continue;
                    }
                    let place = place(label);
                    if let Some((_, saved_label)) = &mut self.saved {
                        let (row, _) = show_row(ui, &item, is_selected, place, None, height);
                        if row.clicked() {
                            saved_label.clone_from(label);
                            (self.selected, self.edit) = (Some(label.to_string()), None);
                        }
                        continue;
                    }
                    let drives = Some(drives.clone());
                    let (row, medium) = show_row(ui, &item, is_selected, place, drives, height);
                    if row.clicked() {
                        (self.selected, self.edit) = (Some(label.to_string()), None);
                    }
                    if let Some(medium) = medium.or(row.double_clicked().then_some(first_place)) {
                        action = Some(Action::Insert(item, medium));
                    }
                }
            },
        );
        action
    }

    /// Shows the field for the new label of an item in its row. Returns the label once the user has confirmed it.
    fn show_label_field(
        &mut self,
        ui: &mut Ui,
        label: &str,
        height: f32,
        has_dialog: bool,
    ) -> Option<String> {
        let Some(Edit::Label(text, has_keyboard)) = &mut self.edit else { return None };
        let size = vec2(ui.available_width(), height);
        let mut field = TextEdit::singleline(text).desired_width(size.x).min_size(size).show(ui);
        let response = &field.response.response;
        if has_dialog {
            // The field takes the keyboard again once the dialog is closed.
            *has_keyboard = false;
        } else if !*has_keyboard {
            select_all(ui, &mut field, text);
            *has_keyboard = true;
        } else if response.lost_focus() {
            if *text == label || ui.input(|input| input.key_pressed(Key::Escape)) {
                self.edit = None;
                return None;
            }
            // The field takes the keyboard again if the label is refused.
            *has_keyboard = false;
            return Some(text.clone());
        }
        None
    }

    /// Shows the progress of an import, a question about the selected item, the field for the label of what is saved,
    /// or the buttons for what else can be done with the selected item.
    fn show_actions(
        &mut self,
        ui: &mut Ui,
        progress: Option<(usize, usize)>,
        has_dialog: bool,
    ) -> Option<Action> {
        if let Some((number, count)) = progress {
            let show_text = |ui: &mut Ui| ui.label(format!("Importing {number} of {count}…"));
            let show_button = |ui: &mut Ui| ui.button("Cancel").clicked();
            let (_, is_stopped) = Sides::new().show(ui, show_text, show_button);
            return is_stopped.then_some(Action::StopImport);
        }
        let item = Item { kind: self.kind, label: self.selected.clone().unwrap_or_default() };
        let is_replaced = matches!(self.edit, Some(Edit::Replacement));
        if is_replaced || matches!(self.edit, Some(Edit::Deletion)) {
            let verb = if is_replaced { "Replace" } else { "Delete" };
            let show_question = |ui: &mut Ui| ui.label(format!("{verb} {}?", item.label));
            // "Cancel" takes the place of the button that asks this, where a double click ends.
            let show_buttons =
                |ui: &mut Ui| (ui.button("Cancel").clicked(), ui.button(verb).clicked());
            let sides = Sides::new().shrink_left().truncate();
            let (_, (is_cancelled, is_confirmed)) = sides.show(ui, show_question, show_buttons);
            if is_cancelled || is_confirmed || ui.input(|input| input.key_pressed(Key::Escape)) {
                self.edit = None;
            }
            let medium = self.saved_medium().filter(|_| is_replaced);
            let action = medium.map_or(Action::Delete(item.clone()), |medium| {
                Action::Save(medium, item.label, true)
            });
            return is_confirmed.then_some(action);
        }
        if let Some((medium, label)) = &mut self.saved {
            let show_field = |ui: &mut Ui| {
                ui.label(match medium {
                    Medium::Tape => "Save the tape as".to_string(),
                    Medium::Disk(drive) => format!("Save disk {} as", *drive + 1),
                });
                let mut field =
                    TextEdit::singleline(label).desired_width(ui.available_width()).show(ui);
                let is_confirmed = field.response.response.lost_focus()
                    && ui.input(|input| input.key_pressed(Key::Enter));
                if !has_dialog && ui.memory(|memory| memory.focused().is_none()) {
                    select_all(ui, &mut field, label);
                }
                is_confirmed
            };
            let show_button = |ui: &mut Ui| ui.button("Save").clicked();
            let (is_confirmed, is_clicked) =
                Sides::new().shrink_left().show(ui, show_field, show_button);
            return (is_confirmed || is_clicked)
                .then(|| Action::Save(*medium, label.clone(), false));
        }

        // The buttons keep their places while nothing is selected.
        let is_enabled = self.selected.is_some() && self.edit.is_none();
        ui.add_enabled_ui(is_enabled, |ui| {
            let show_buttons = |ui: &mut Ui| {
                let is_edited = ui.button("Rename").clicked();
                let mut action = None;
                if ui.button("Duplicate").clicked() {
                    action = Some(Action::Duplicate(item.clone()));
                }
                if ui.button("Export…").clicked() {
                    action = Some(Action::Export(item.clone()));
                }
                (is_edited, action)
            };
            let show_deletion = |ui: &mut Ui| ui.button("Delete…").clicked();
            let ((is_edited, action), is_deleted) =
                Sides::new().show(ui, show_buttons, show_deletion);
            if is_edited {
                self.edit_label();
            } else if is_deleted {
                self.edit = Some(Edit::Deletion);
            }
            action
        })
        .inner
    }
}

/// Gives the keyboard to a field, and selects its text.
fn select_all(ui: &Ui, field: &mut TextEditOutput, text: &str) {
    let response = &field.response.response;
    response.request_focus();
    field.state.cursor.set_char_range(Some(CCursorRange::select_all_str(text)));
    field.state.clone().store(ui.ctx(), response.id);
}

/// Shows the row of an item, with its place, and with the buttons that insert it if it is selected. Disks can go in the
/// given drives, and nothing can be inserted without them. Returns the response of the row, and where the user wants to
/// insert the item.
fn show_row(
    ui: &mut Ui,
    item: &Item,
    is_selected: bool,
    place: Option<Medium>,
    drives: Option<Range<usize>>,
    height: f32,
) -> (Response, Option<Medium>) {
    let size = vec2(ui.available_width(), height);
    let (area, row) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact_selectable(&row, is_selected);
    if is_selected || row.hovered() || row.has_focus() {
        let (color, stroke) = (visuals.weak_bg_fill, visuals.bg_stroke);
        ui.painter().rect(area, visuals.corner_radius, color, stroke, StrokeKind::Inside);
    }
    let margins = vec2(ui.spacing().button_padding.x, 0.0);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area.shrink2(margins)));
    ui.style_mut().interaction.selectable_labels = false;
    ui.visuals_mut().override_text_color = Some(visuals.text_color());

    // These are shown from right to left.
    let show_place = |ui: &mut Ui| {
        let mut target = None;
        match drives.filter(|_| is_selected) {
            Some(_) if item.kind == Kind::Tape => {
                if place.is_none() && ui.small_button("Insert").clicked() {
                    target = Some(Medium::Tape);
                }
            }
            Some(drives) if drives.is_empty() => {
                ui.label("No disk unit");
            }
            Some(drives) => {
                for drive in drives.rev() {
                    let button = Button::new((drive + 1).to_string()).small();
                    let button = button.min_size(vec2(height, 0.0));
                    let is_other = place != Some(Medium::Disk(drive));
                    if ui.add_enabled(is_other, button).clicked() {
                        target = Some(Medium::Disk(drive));
                    }
                }
                ui.label("Insert in drive");
                ui.add_space(ui.spacing().item_spacing.x);
            }
            None => {}
        }
        let place = place.map(|place| match place {
            Medium::Disk(drive) => format!("In drive {}", drive + 1),
            Medium::Tape => "In the recorder".to_string(),
        });
        // Weak text is hard to read on the color of the selection.
        place.map(|place| if is_selected { ui.label(place) } else { ui.weak(place) });
        target
    };
    let sides = Sides::new().height(height).shrink_left().truncate();
    let (label, target) = sides.show(&mut ui, |ui| ui.label(&item.label).id, show_place);
    row.widget_info(|| WidgetInfo {
        selected: Some(is_selected),
        enabled: ui.is_enabled(),
        ..WidgetInfo::new(Role::Button)
    });
    (row.labelled_by(label), target)
}
