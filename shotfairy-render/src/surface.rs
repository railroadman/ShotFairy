//! `AnnotationCanvas` interaction: press/drag/release gestures, hit tests, selection, eraser,
//! zoom and pan. Display coordinates are the surface's own; marks keep image pixels.

use shotfairy_core::models::{AnnotationFill, AnnotationLineStyle, AnnotationShape};
use tiny_skia::Pixmap;
use uuid::Uuid;

use crate::canvas::{self, BlurCache, CanvasView};
use crate::color::{Accent, Color};
use crate::export::in_paint_order;
use crate::geometry::{self, editor, resize, NoteBadge, Pt, Rect};
use crate::image::RgbaImage;
use crate::mark::{EditorTool, Mark};
use crate::paint::{self, Pen};
use crate::text;

const GESTURE_THRESHOLD: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    Cross,
    Hand,
    SizeNwse,
    SizeNesw,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SurfaceEvent {
    Created(Uuid),
    Activated(Uuid),
    SelectionChanged(Option<Uuid>),
    NoteHovered(Option<Uuid>),
    Changed,
    ViewChanged,
    CropRequested(Rect),
}

/// `AnnotationRules.PressTarget`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressTarget {
    Pan,
    Erase,
    CropDraft,
    Activate,
    CommentAnchor,
    ResizeHandle,
    Object,
    Deselect,
    Empty,
}

/// `AnnotationRules.PressTargetOf`
#[allow(clippy::too_many_arguments)]
pub fn press_target_of(
    tool: EditorTool,
    panning: bool,
    click_count: u32,
    on_anchor: bool,
    on_selected_handle: bool,
    on_object: bool,
    activatable: bool,
    has_selection: bool,
) -> PressTarget {
    if panning {
        return PressTarget::Pan;
    }
    match tool {
        EditorTool::Crop => PressTarget::CropDraft,
        EditorTool::Eraser => PressTarget::Erase,
        _ if click_count == 2 && activatable => PressTarget::Activate,
        _ if on_anchor => PressTarget::CommentAnchor,
        _ if on_selected_handle => PressTarget::ResizeHandle,
        _ if on_object => PressTarget::Object,
        _ if tool == EditorTool::Select || has_selection => PressTarget::Deselect,
        _ => PressTarget::Empty,
    }
}

/// Appearance a new mark takes (`ActiveColor`, `ActiveThickness`, …).
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveStyle {
    pub color: Color,
    pub thickness: f64,
    pub arrow_style: String,
    pub shape: AnnotationShape,
    pub fill: AnnotationFill,
    pub fill_color: Option<Color>,
    pub font_size: f64,
    pub line_style: AnnotationLineStyle,
}

impl Default for ActiveStyle {
    fn default() -> Self {
        Self {
            color: Color::DEFAULT_STROKE,
            thickness: 4.0,
            arrow_style: "straight".into(),
            shape: AnnotationShape::Rectangle,
            fill: AnnotationFill::None,
            fill_color: None,
            font_size: text::marks::DEFAULT_FONT_SIZE,
            line_style: AnnotationLineStyle::Solid,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Margin {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Margin {
    pub fn is_set(&self) -> bool {
        self.left > 0.0 || self.top > 0.0 || self.right > 0.0 || self.bottom > 0.0
    }
}

struct Manipulation {
    start: Pt,
    original_points: Vec<Pt>,
    original_segments: Vec<Vec<Pt>>,
    original_bounds: Rect,
    corner: Option<usize>,
    changed: bool,
    moved: bool,
}

struct AnchorDrag {
    id: Uuid,
    origin_points: Vec<Pt>,
    origin_offset: Option<Pt>,
    start: Pt,
    moved: bool,
}

struct BadgeDrag {
    id: Uuid,
    origin_offset: Option<Pt>,
    start: Pt,
    moved: bool,
}

pub struct Surface {
    pub image: RgbaImage,
    /// Changes whenever `image` is replaced; keys the blur cache.
    pub image_id: u64,
    pub marks: Vec<Mark>,
    pub tool: EditorTool,
    pub active: ActiveStyle,
    /// `UiLanguage.Text("Текст")`: text of a fresh text mark.
    pub default_text: String,
    pub editing_text_id: Option<Uuid>,
    pub image_padding: f64,
    pub field_margin: Margin,
    pub panning: bool,
    pub accent: Accent,
    pub size: (f64, f64),
    pub cursor: Cursor,
    pub events: Vec<SurfaceEvent>,
    view_scale: Option<f64>,
    view_offset: Pt,
    image_rect: Rect,
    selected: Option<Uuid>,
    draft: Option<Mark>,
    gesture_start: Option<Pt>,
    manipulation: Option<Manipulation>,
    anchor_drag: Option<AnchorDrag>,
    badge_drag: Option<BadgeDrag>,
    pan: Option<(Pt, Pt)>,
    erase_hover: Option<Uuid>,
    anchor_hover: Option<Uuid>,
    badge_hover: Option<Uuid>,
    blur_cache: BlurCache,
    blurred: Option<(u64, Pixmap)>,
}

impl Surface {
    pub fn new(image: RgbaImage, marks: Vec<Mark>) -> Self {
        Self {
            image,
            image_id: 0,
            marks,
            tool: EditorTool::Select,
            active: ActiveStyle::default(),
            default_text: "Текст".into(),
            editing_text_id: None,
            image_padding: 28.0,
            field_margin: Margin::default(),
            panning: false,
            accent: Accent::FALLBACK,
            size: (1.0, 1.0),
            cursor: Cursor::Arrow,
            events: Vec::new(),
            view_scale: None,
            view_offset: Pt::default(),
            image_rect: Rect::default(),
            selected: None,
            draft: None,
            gesture_start: None,
            manipulation: None,
            anchor_drag: None,
            badge_drag: None,
            pan: None,
            erase_hover: None,
            anchor_hover: None,
            badge_hover: None,
            blur_cache: BlurCache::default(),
            blurred: None,
        }
    }

    pub fn set_image(&mut self, image: RgbaImage) {
        self.image = image;
        self.image_id = self.image_id.wrapping_add(1);
        self.blur_cache.invalidate();
        self.blurred = None;
    }

    pub fn take_events(&mut self) -> Vec<SurfaceEvent> {
        std::mem::take(&mut self.events)
    }

    fn width(&self) -> f64 {
        self.image.width as f64
    }

    fn height(&self) -> f64 {
        self.image.height as f64
    }

    pub fn view_scale(&self) -> Option<f64> {
        self.view_scale
    }

    pub fn view_offset(&self) -> Pt {
        self.view_offset
    }

    pub fn set_view(&mut self, scale: Option<f64>, offset: Pt) {
        self.view_offset = offset;
        if self.view_scale != scale {
            self.view_scale = scale;
            self.events.push(SurfaceEvent::ViewChanged);
        }
        self.layout();
    }

    pub fn image_rect(&self) -> Rect {
        self.image_rect
    }

    /// `FitScale`
    pub fn fit_scale(&self) -> f64 {
        if self.image.width == 0 || self.image.height == 0 {
            return 1.0;
        }
        ((self.size.0 - self.image_padding * 2.0).max(1.0) / self.width()).min((self.size.1 - self.image_padding * 2.0).max(1.0) / self.height())
    }

    /// The image rectangle `OnRender` computes.
    pub fn layout(&mut self) {
        let (w, h) = self.size;
        self.image_rect = match self.view_scale {
            Some(scale) => {
                self.view_offset = editor::clamp_offset((self.width(), self.height()), scale, self.size, self.view_offset);
                Rect::xywh(-self.view_offset.x, -self.view_offset.y, self.width() * scale, self.height() * scale)
            }
            None if self.field_margin.is_set() => {
                let m = self.field_margin;
                Rect::xywh(m.left, m.top, (w - m.left - m.right).max(1.0), (h - m.top - m.bottom).max(1.0))
            }
            None => editor::fit_rect(self.width(), self.height(), w, h, self.image_padding),
        };
    }

    pub fn view(&self) -> CanvasView {
        CanvasView {
            image_width: self.image.width,
            image_height: self.image.height,
            target: self.image_rect,
            accent: self.accent,
            include_selection: true,
            editing_text_id: self.editing_text_id,
            anchor_hover: self.anchor_hover,
        }
    }

    fn display_scale(&self) -> f64 {
        if self.image.width == 0 || self.image_rect.width <= 0.0 {
            1.0
        } else {
            self.image_rect.width / self.width()
        }
    }

    pub fn to_display(&self, p: Pt) -> Pt {
        self.view().map(p)
    }

    pub fn to_image(&self, p: Pt) -> Pt {
        self.view().unmap(p)
    }

    fn clamp_to_image(&self, p: Pt) -> Pt {
        Pt::new(p.x.clamp(0.0, self.width()), p.y.clamp(0.0, self.height()))
    }

    pub fn display_bounds(&self, mark: &Mark) -> Rect {
        self.view().display_bounds(mark).unwrap_or_default()
    }

    pub fn badge(&self, mark: &Mark) -> NoteBadge {
        canvas::badge_of(mark, &self.view())
    }

    pub fn selected(&self) -> Option<Uuid> {
        self.selected
    }

    pub fn selected_mark(&self) -> Option<&Mark> {
        self.selected.and_then(|id| self.mark(id))
    }

    pub fn mark(&self, id: Uuid) -> Option<&Mark> {
        self.marks.iter().find(|m| m.id == id)
    }

    pub fn mark_mut(&mut self, id: Uuid) -> Option<&mut Mark> {
        self.marks.iter_mut().find(|m| m.id == id)
    }

    pub fn is_busy(&self) -> bool {
        self.draft.is_some() || self.manipulation.is_some() || self.anchor_drag.is_some() || self.badge_drag.is_some() || self.pan.is_some()
    }

    /// `Select`
    pub fn select(&mut self, id: Option<Uuid>) {
        let id = id.filter(|id| self.marks.iter().any(|m| m.id == *id));
        for mark in &mut self.marks {
            mark.is_selected = Some(mark.id) == id;
        }
        self.selected = id;
        self.events.push(SurfaceEvent::SelectionChanged(id));
    }

    /// `BringToFront`
    pub fn bring_to_front(&mut self, id: Uuid) {
        if let Some(index) = self.marks.iter().position(|m| m.id == id) {
            if index != self.marks.len() - 1 {
                let mark = self.marks.remove(index);
                self.marks.push(mark);
            }
        }
    }

    fn painted(&self) -> Vec<&Mark> {
        in_paint_order(&self.marks, |m| m.kind == EditorTool::Comment)
    }

    /// `FindResizeHandle`
    fn find_resize_handle(&self, display: Pt) -> Option<(Uuid, usize)> {
        let mark = self.selected_mark().filter(|m| canvas::has_resize_handles(m))?;
        resize::hit_corner(self.display_bounds(mark), display, 10.0).map(|corner| (mark.id, corner))
    }

    /// `HitTestAnnotation`
    pub fn hit_test(&self, image_point: Pt) -> Option<Uuid> {
        self.painted().into_iter().rev().find(|mark| {
            if mark.kind.is_path() {
                let width = 6.0f64.max(mark.thickness / 2.0 + 4.0);
                mark.path_segments().any(|segment| geometry::distance_to_polyline(segment, image_point) <= width)
            } else {
                let Some(bounds) = mark.bounds() else { return false };
                let slack = if mark.kind == EditorTool::Text { 4.0 } else { 8.0f64.max(mark.thickness / 2.0 + 4.0) };
                bounds.inflate(slack, slack).contains(image_point)
            }
        })
        .map(|m| m.id)
    }

    /// `FindLeaderAnchor`
    fn find_leader_anchor(&self, display: Pt) -> Option<Uuid> {
        self.marks
            .iter()
            .rev()
            .find(|m| m.kind == EditorTool::Comment && !m.label.is_empty() && !m.points.is_empty() && (display - self.to_display(m.points[0])).length() <= 7.0)
            .map(|m| m.id)
    }

    /// `FindMoveHandle`
    fn find_move_handle(&self, display: Pt) -> Option<Uuid> {
        self.painted().into_iter().rev().find(|m| self.is_move_handle(m, display)).map(|m| m.id)
    }

    fn is_move_handle(&self, mark: &Mark, point: Pt) -> bool {
        if mark.points.is_empty() {
            return false;
        }
        let scale = self.display_scale();
        let reach = 6.0f64.max(mark.thickness * scale);
        match mark.kind {
            EditorTool::Comment => self.badge(mark).contains(point, 4.0),
            EditorTool::Arrow | EditorTool::Line => {
                mark.points.len() >= 2
                    && geometry::distance_to_polyline(
                        &geometry::arrow_shaft(self.to_display(mark.points[0]), self.to_display(mark.points[1]), mark.drawn_arrow_style()),
                        point,
                    ) <= reach
            }
            EditorTool::Pen | EditorTool::Highlight => {
                let reach = 6.0f64.max(mark.thickness * scale / 2.0 + 4.0);
                mark.path_segments().any(|segment| {
                    let display: Vec<Pt> = segment.iter().map(|&p| self.to_display(p)).collect();
                    geometry::distance_to_polyline(&display, point) <= reach
                })
            }
            _ => {
                let bounds = self.display_bounds(mark);
                if !bounds.inflate(8.0, 8.0).contains(point) {
                    return false;
                }
                if has_interior_grab(mark) || bounds.width < 24.0 || bounds.height < 24.0 {
                    return true;
                }
                !bounds.inflate(-(8.0f64.min(bounds.width / 2.0)), -(8.0f64.min(bounds.height / 2.0))).contains(point)
            }
        }
    }

    fn erase_target(&self, display: Pt) -> Option<Uuid> {
        self.find_move_handle(display).or_else(|| self.hit_test(self.to_image(display)))
    }

    /// `BeginGesture`
    pub fn begin_gesture(&mut self, point: Pt, click_count: u32) {
        self.layout();
        let panning = self.panning && self.view_scale.is_some();
        if !panning && !self.image_rect.contains(point) {
            return;
        }
        let image_point = self.to_image(point);
        let anchor = self.find_leader_anchor(point);
        let handle = self.find_resize_handle(point);
        let object = self.find_move_handle(point).or_else(|| self.hit_test(image_point));
        let hit = self.hit_test(image_point);
        let activatable = hit.and_then(|id| self.mark(id)).is_some_and(|m| matches!(m.kind, EditorTool::Text | EditorTool::Comment));
        let target = press_target_of(self.tool, panning, click_count, anchor.is_some(), handle.is_some(), object.is_some(), activatable, self.selected.is_some());
        match target {
            PressTarget::Pan => self.pan = Some((point, self.view_offset)),
            PressTarget::Erase => {
                if let Some(id) = self.erase_target(point) {
                    self.select(None);
                    self.marks.retain(|m| m.id != id);
                    self.erase_hover = None;
                    self.events.push(SurfaceEvent::Changed);
                }
            }
            PressTarget::Activate => {
                let id = hit.unwrap();
                self.select(Some(id));
                self.events.push(SurfaceEvent::Activated(id));
            }
            PressTarget::CommentAnchor => {
                let id = anchor.unwrap();
                self.select(Some(id));
                let mark = self.mark(id).unwrap();
                self.anchor_drag = Some(AnchorDrag { id, origin_points: mark.points.clone(), origin_offset: mark.note_offset, start: image_point, moved: false });
            }
            PressTarget::ResizeHandle | PressTarget::Object => {
                let id = handle.map(|(id, _)| id).or(object);
                self.select(id);
                let Some(mark) = id.and_then(|id| self.mark(id)) else { return };
                if mark.kind.is_path() {
                    return;
                }
                if mark.kind == EditorTool::Comment && handle.is_none() {
                    self.badge_drag = Some(BadgeDrag { id: mark.id, origin_offset: mark.note_offset, start: image_point, moved: false });
                    return;
                }
                self.manipulation = Some(Manipulation {
                    start: image_point,
                    original_points: mark.points.clone(),
                    original_segments: mark.additional_path_segments.clone(),
                    original_bounds: mark.bounds().unwrap_or_default(),
                    corner: handle.map(|(_, corner)| corner),
                    changed: false,
                    moved: false,
                });
            }
            PressTarget::Deselect => self.select(None),
            PressTarget::CropDraft | PressTarget::Empty => {
                self.select(None);
                let tool = self.tool;
                let active = &self.active;
                self.draft = Some(Mark {
                    kind: tool,
                    arrow_style: active.arrow_style.clone(),
                    shape: if matches!(tool, EditorTool::Rectangle | EditorTool::Blur) { active.shape } else { AnnotationShape::Rectangle },
                    fill: if tool == EditorTool::Rectangle { active.fill } else { AnnotationFill::None },
                    fill_color: if tool == EditorTool::Rectangle { active.fill_color } else { None },
                    color: active.color,
                    thickness: active.thickness,
                    line_style: active.line_style,
                    text: if tool == EditorTool::Text { self.default_text.clone() } else { String::new() },
                    font_size: active.font_size,
                    points: vec![image_point, image_point],
                    ..Mark::default()
                });
                self.gesture_start = Some(image_point);
            }
        }
    }

    /// `UpdateGesture`
    pub fn update_gesture(&mut self, display: Pt, pressed: bool) {
        self.layout();
        let scale = self.display_scale();
        if pressed {
            if let Some((start, origin)) = self.pan {
                self.view_offset = origin - (display - start);
                self.layout();
                return;
            }
        }
        if pressed && self.anchor_drag.is_some() {
            let point = self.clamp_to_image(self.to_image(display));
            let drag = self.anchor_drag.as_mut().unwrap();
            let delta = point - drag.start;
            if drag.moved || delta.length() * scale >= GESTURE_THRESHOLD {
                drag.moved = true;
                let (id, points, offset) = (drag.id, drag.origin_points.clone(), drag.origin_offset);
                self.bring_to_front(id);
                let (w, h) = (self.width(), self.height());
                let mark = self.mark_mut(id).unwrap();
                for (target, origin) in mark.points.iter_mut().zip(points) {
                    let moved = origin + delta;
                    *target = Pt::new(moved.x.clamp(0.0, w), moved.y.clamp(0.0, h));
                }
                if let Some(offset) = offset {
                    mark.note_offset = Some(Pt::new(offset.x - delta.x, offset.y - delta.y));
                }
            }
            return;
        }
        if pressed && self.badge_drag.is_some() {
            let point = self.to_image(display);
            let drag = self.badge_drag.as_mut().unwrap();
            let delta = point - drag.start;
            if drag.moved || delta.length() * scale >= GESTURE_THRESHOLD {
                drag.moved = true;
                let (id, offset) = (drag.id, drag.origin_offset.unwrap_or_default());
                self.bring_to_front(id);
                self.mark_mut(id).unwrap().note_offset = Some(offset + delta);
            }
            return;
        }
        if pressed && self.manipulation.is_some() && self.selected.is_some() {
            let point = self.clamp_to_image(self.to_image(display));
            let limit = Rect::xywh(0.0, 0.0, self.width(), self.height());
            let id = self.selected.unwrap();
            let manipulation = self.manipulation.as_mut().unwrap();
            if !manipulation.moved && (point - manipulation.start).length() * scale < GESTURE_THRESHOLD {
                return;
            }
            manipulation.moved = true;
            manipulation.changed = true;
            let bounds = manipulation.original_bounds;
            let points = manipulation.original_points.clone();
            let segments = manipulation.original_segments.clone();
            let corner = manipulation.corner;
            let start = manipulation.start;
            self.bring_to_front(id);
            let mark = self.mark_mut(id).unwrap();
            let map: Box<dyn Fn(Pt) -> Pt> = match corner {
                Some(corner) => {
                    let resized = resize::resize(bounds, corner, point, limit, 2.0);
                    Box::new(move |p| resize::map(p, bounds, resized))
                }
                None => {
                    let delta = point - start;
                    let delta = Pt::new(
                        delta.x.clamp(-bounds.left(), limit.width - bounds.right()),
                        delta.y.clamp(-bounds.top(), limit.height - bounds.bottom()),
                    );
                    Box::new(move |p| p + delta)
                }
            };
            for (target, origin) in mark.points.iter_mut().zip(points) {
                *target = map(origin);
            }
            for (segment, origin) in mark.additional_path_segments.iter_mut().zip(segments) {
                for (target, origin) in segment.iter_mut().zip(origin) {
                    *target = map(origin);
                }
            }
            return;
        }
        if pressed && self.draft.is_some() && self.gesture_start.is_some() {
            let start = self.gesture_start.unwrap();
            let image_point = self.to_image(display);
            let clamped = self.clamp_to_image(image_point);
            let draft = self.draft.as_mut().unwrap();
            if draft.kind == EditorTool::Comment {
                draft.note_offset = Some(image_point - start);
            } else if draft.kind.is_path() {
                draft.points.push(clamped);
            } else if draft.points.len() > 1 {
                draft.points[1] = clamped;
            }
            return;
        }
        self.update_cursor(display);
    }

    /// `UpdateCursor`
    fn update_cursor(&mut self, display: Pt) {
        if self.panning && self.view_scale.is_some() {
            self.cursor = Cursor::Hand;
            return;
        }
        if self.tool == EditorTool::Eraser {
            self.erase_hover = self.erase_target(display);
            self.cursor = if self.erase_hover.is_some() { Cursor::Hand } else { Cursor::Arrow };
            return;
        }
        self.erase_hover = None;
        self.anchor_hover = self.find_leader_anchor(display);
        if self.anchor_hover.is_some() {
            self.cursor = Cursor::Hand;
            return;
        }
        if let Some((_, corner)) = self.find_resize_handle(display) {
            self.cursor = if corner == 0 || corner == 2 { Cursor::SizeNwse } else { Cursor::SizeNesw };
            return;
        }
        let handle = self.find_move_handle(display);
        let comment = handle.filter(|id| self.mark(*id).is_some_and(|m| m.kind == EditorTool::Comment));
        if comment != self.badge_hover {
            self.badge_hover = comment;
            self.events.push(SurfaceEvent::NoteHovered(comment));
        }
        self.cursor = if handle.is_some() {
            Cursor::Hand
        } else if !matches!(self.tool, EditorTool::Select | EditorTool::Eraser) && self.image_rect.contains(display) {
            Cursor::Cross
        } else {
            Cursor::Arrow
        };
    }

    /// `GestureHasSize`
    fn gesture_has_size(&self, mark: &Mark) -> bool {
        if matches!(mark.kind, EditorTool::Text | EditorTool::Comment) {
            return true;
        }
        if mark.points.len() < 2 {
            return false;
        }
        if mark.kind.is_path() {
            return mark.points.len() > 2;
        }
        (mark.points[1] - mark.points[0]).length() * self.display_scale() >= GESTURE_THRESHOLD
    }

    /// `EndGesture`
    pub fn end_gesture(&mut self) {
        if self.pan.take().is_some() {
            return;
        }
        if let Some(drag) = self.anchor_drag.take() {
            if drag.moved {
                self.events.push(SurfaceEvent::Changed);
            }
            return;
        }
        if let Some(drag) = self.badge_drag.take() {
            if drag.moved {
                self.events.push(SurfaceEvent::Changed);
            }
            return;
        }
        if let Some(manipulation) = self.manipulation.take() {
            if manipulation.changed {
                self.events.push(SurfaceEvent::Changed);
            }
            return;
        }
        let Some(mut draft) = self.draft.take() else { return };
        self.gesture_start = None;
        if draft.kind == EditorTool::Comment {
            if let Some(offset) = draft.note_offset {
                if offset.length() * self.display_scale() < GESTURE_THRESHOLD {
                    draft.note_offset = None;
                }
            }
        }
        if !self.gesture_has_size(&draft) {
            return;
        }
        if draft.kind == EditorTool::Crop {
            self.events.push(SurfaceEvent::CropRequested(draft.bounds().unwrap_or_default()));
            return;
        }
        draft.label.clear();
        fit_text(&mut draft);
        let (id, is_path) = (draft.id, draft.kind.is_path());
        self.marks.push(draft);
        if !is_path {
            self.select(Some(id));
        }
        self.events.push(SurfaceEvent::Created(id));
    }

    /// `OnLostMouseCapture`
    pub fn cancel_gesture(&mut self) {
        self.pan = None;
        self.anchor_drag = None;
        self.badge_drag = None;
        self.draft = None;
        self.gesture_start = None;
        self.manipulation = None;
    }

    pub fn leave(&mut self) {
        self.erase_hover = None;
    }

    /// `OnKeyDown`: Delete removes the selection, Esc drops the draft or the selection.
    /// Returns whether the key was handled.
    pub fn key_delete(&mut self) -> bool {
        let Some(id) = self.selected else { return false };
        self.select(None);
        self.marks.retain(|m| m.id != id);
        self.events.push(SurfaceEvent::Changed);
        true
    }

    pub fn key_escape(&mut self) -> bool {
        if self.draft.is_some() {
            self.draft = None;
            self.gesture_start = None;
            true
        } else if self.selected.is_some() {
            self.select(None);
            true
        } else {
            false
        }
    }

    /// Mouse wheel: Ctrl zooms around the cursor, otherwise scrolls a zoomed view.
    pub fn wheel(&mut self, delta: f64, cursor: Pt, ctrl: bool, shift: bool) -> bool {
        if self.view_scale.is_none() && !ctrl {
            return false;
        }
        if ctrl {
            self.zoom_by_notches(delta, cursor);
        } else {
            let step = delta * -0.6;
            self.view_offset = self.view_offset + if shift { Pt::new(step, 0.0) } else { Pt::new(0.0, step) };
            self.layout();
        }
        true
    }

    /// `ZoomByNotches`
    pub fn zoom_by_notches(&mut self, delta: f64, cursor: Pt) {
        let fit = self.fit_scale();
        let scale = self.view_scale.unwrap_or(fit);
        let offset = match self.view_scale {
            Some(_) => self.view_offset,
            None => Pt::new(-(self.size.0 - self.width() * scale) / 2.0, -(self.size.1 - self.height() * scale) / 2.0),
        };
        let floor = fit.min(1.0);
        let next = (scale * 1.1f64.powf(delta / 120.0)).clamp(floor, 1.0);
        if next <= floor {
            self.set_view(None, Pt::default());
        } else {
            self.set_view(Some(next), editor::zoom_around(cursor, offset, scale, next));
        }
    }

    /// The blurred image as a pixmap, rebuilt only when the blur cache recomputes.
    fn take_blurred(&mut self) -> (u64, Pixmap) {
        let manipulating_blur = self.manipulation.is_some() && self.selected_mark().is_some_and(Mark::is_blurred);
        self.blur_cache.get(&self.image, self.image_id, &self.marks, manipulating_blur);
        let key = self.blur_cache.key().unwrap_or_default();
        match self.blurred.take() {
            Some((cached, pixmap)) if cached == key => (key, pixmap),
            _ => (key, self.blur_cache.image().expect("blur cache filled").to_pixmap()),
        }
    }

    /// `OnRender` into a pixmap of `size` × `device_scale` pixels.
    pub fn render(&mut self, device_scale: f32) -> Pixmap {
        paint::with_device_scale(device_scale, || self.render_scaled(device_scale))
    }

    fn render_scaled(&mut self, device_scale: f32) -> Pixmap {
        self.layout();
        let width = (self.size.0 * device_scale as f64).ceil().max(1.0) as u32;
        let height = (self.size.1 * device_scale as f64).ceil().max(1.0) as u32;
        let mut pixmap = Pixmap::new(width, height).expect("surface size");
        if self.field_margin.is_set() {
            pixmap.fill(Color::FIELD.to_skia());
        }
        if let Some(path) = paint::rect_path(self.image_rect) {
            paint::fill_color_path(&mut pixmap, &path, Color::WHITE);
        }
        let view = self.view();
        let (key, blurred) = self.take_blurred();
        canvas::draw_scene(&mut pixmap, &blurred, &self.marks, &view, false);
        self.blurred = Some((key, blurred));
        if let Some(mark) = self.erase_hover.and_then(|id| self.mark(id)) {
            if let Some(path) = paint::rect_path(self.display_bounds(mark)) {
                paint::stroke_path(&mut pixmap, &path, &Pen::new(Color::rgb(255, 59, 48), 1.5));
            }
        }
        if self.manipulation.is_some() {
            if let Some(mark) = self.selected_mark().filter(|m| m.is_blurred()) {
                let pen = Pen::new(Color::rgb(30, 144, 255), 1.5);
                paint::draw_box_shape(&mut pixmap, Some(Color::BLACK), Some(&pen), mark.shape, self.display_bounds(mark), view.scale());
            }
        }
        if let Some(draft) = &self.draft {
            canvas::draw_mark(&mut pixmap, draft, &view, true, true);
        }
        pixmap
    }
}

/// `HasInteriorGrab`
fn has_interior_grab(mark: &Mark) -> bool {
    matches!(mark.kind, EditorTool::Text | EditorTool::Blur) || (mark.kind == EditorTool::Rectangle && mark.fill != AnnotationFill::None)
}

/// `TextMarkMetrics.Fit`
pub fn fit_text(mark: &mut Mark) {
    if mark.kind != EditorTool::Text || mark.points.is_empty() {
        return;
    }
    let (w, h) = text::marks::measure_mark(&mark.text, mark.font_size);
    let origin = mark.points[0];
    if mark.points.len() < 2 {
        mark.points.push(origin);
    }
    mark.points[1] = Pt::new(origin.x + w, origin.y + h);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> Surface {
        let mut surface = Surface::new(RgbaImage::filled(400, 200, [255, 255, 255, 255]), Vec::new());
        surface.image_padding = 0.0;
        surface.size = (480.0, 300.0);
        surface.layout();
        surface
    }

    fn gesture(surface: &mut Surface, from: Pt, path: &[Pt]) {
        surface.begin_gesture(from, 1);
        for &p in path {
            surface.update_gesture(p, true);
        }
        surface.end_gesture();
    }

    fn changes(surface: &mut Surface) -> usize {
        surface.take_events().iter().filter(|e| **e == SurfaceEvent::Changed).count()
    }

    /// `AnnotationCanvas.VerifyGestureRules`
    #[test]
    fn gesture_rules() {
        let mut s = surface();
        let p = Pt::new;
        s.tool = EditorTool::Rectangle;
        gesture(&mut s, p(100.0, 100.0), &[]);
        assert!(s.marks.is_empty() && s.selected().is_none(), "a click that did not travel draws nothing");
        gesture(&mut s, p(100.0, 100.0), &[p(102.0, 100.0)]);
        assert!(s.marks.is_empty(), "two pixels of tremor are not a mark");
        gesture(&mut s, p(100.0, 100.0), &[p(160.0, 160.0)]);
        assert!(s.marks.len() == 1 && s.selected() == Some(s.marks[0].id), "a gesture over the threshold draws and selects");

        s.tool = EditorTool::Pen;
        s.select(None);
        gesture(&mut s, p(200.0, 200.0), &[p(220.0, 215.0), p(250.0, 240.0)]);
        assert!(s.marks.len() == 2 && s.selected().is_none(), "a pen stroke is drawn and not selected");

        s.tool = EditorTool::Rectangle;
        s.select(Some(s.marks[0].id));
        gesture(&mut s, p(430.0, 60.0), &[]);
        assert!(s.selected().is_none() && s.marks.len() == 2, "a click on empty space only drops the selection");

        s.tool = EditorTool::Select;
        s.select(Some(s.marks[0].id));
        gesture(&mut s, p(380.0, 40.0), &[p(430.0, 90.0)]);
        assert!(s.selected().is_none() && s.marks.len() == 2, "a select drag over empty space draws nothing");

        let bounds = s.display_bounds(&s.marks[0]);
        let edge = p(bounds.left(), bounds.top() + bounds.height / 2.0);
        s.update_gesture(edge, false);
        assert_eq!(s.cursor, Cursor::Hand, "the edge of a mark shows the hand");

        s.take_events();
        s.tool = EditorTool::Eraser;
        s.update_gesture(edge, false);
        assert!(s.cursor == Cursor::Hand && s.erase_hover == Some(s.marks[0].id));
        s.update_gesture(p(430.0, 60.0), false);
        assert!(s.cursor == Cursor::Arrow && s.erase_hover.is_none());
        let pen = s.marks[1].id;
        gesture(&mut s, edge, &[]);
        assert!(s.marks.len() == 1 && s.marks[0].id == pen && changes(&mut s) == 1, "the eraser removes one mark once");

        s.tool = EditorTool::Rectangle;
        s.update_gesture(p(430.0, 60.0), false);
        assert_eq!(s.cursor, Cursor::Cross);
        s.tool = EditorTool::Select;
        s.update_gesture(p(430.0, 60.0), false);
        assert_eq!(s.cursor, Cursor::Arrow);
        s.tool = EditorTool::Rectangle;
        s.update_gesture(p(240.0, 5.0), false);
        assert_eq!(s.cursor, Cursor::Arrow, "outside the capture the pointer is the arrow");

        let mut highlight = Mark::new(EditorTool::Highlight);
        highlight.thickness = 48.0;
        highlight.points = vec![p(40.0, 40.0), p(140.0, 40.0)];
        s.marks = vec![highlight];
        assert!(s.hit_test(p(90.0, 40.0)).is_some());
        assert!(s.hit_test(p(90.0, 80.0)).is_none());
        s.marks.clear();

        let area = s.image_rect();
        let at = |x: f64, y: f64| p(area.x + area.width * x, area.y + area.height * y);
        s.tool = EditorTool::Comment;
        gesture(&mut s, at(0.4, 0.35), &[]);
        assert!(s.marks.len() == 1 && s.marks[0].kind == EditorTool::Comment, "one press puts one pin down");
        let pin = s.marks[0].id;
        s.marks[0].label = "A1".into();
        s.marks[0].note_offset = Some(p(400.0 * 0.15, -200.0 * 0.1));
        let center = s.badge(&s.marks[0]).center;
        gesture(&mut s, center, &[]);
        assert!(s.marks.len() == 1 && s.selected() == Some(pin), "a press on the badge selects the pin");
        s.select(None);
        let anchor = s.to_display(s.marks[0].points[0]);
        gesture(&mut s, anchor, &[]);
        assert!(s.marks.len() == 1 && s.selected() == Some(pin), "a press on the anchor takes the anchor");

        s.tool = EditorTool::Rectangle;
        s.select(None);
        gesture(&mut s, at(0.1, 0.6), &[at(0.45, 0.9)]);
        let rect = s.marks.iter().find(|m| m.kind == EditorTool::Rectangle).unwrap().id;
        s.select(Some(rect));
        s.tool = EditorTool::Comment;
        let comments = |s: &Surface| s.marks.iter().filter(|m| m.kind == EditorTool::Comment).count();
        gesture(&mut s, at(0.8, 0.12), &[]);
        assert!(s.selected().is_none() && comments(&s) == 1, "with a selection a press only drops it");
        gesture(&mut s, at(0.8, 0.12), &[]);
        assert_eq!(comments(&s), 2);
        s.select(Some(pin));
        let count = s.marks.len();
        gesture(&mut s, at(0.92, 0.85), &[]);
        assert!(s.selected().is_none() && s.marks.len() == count);
        gesture(&mut s, at(0.92, 0.85), &[]);
        assert_eq!(s.marks.len(), count + 1);

        s.marks.clear();
        s.select(None);
        s.tool = EditorTool::Rectangle;
        gesture(&mut s, at(0.1, 0.1), &[at(0.45, 0.45)]);
        let frame = s.marks[0].id;
        s.take_events();
        let bounds = s.display_bounds(&s.marks[0]);
        let edge = p(bounds.left(), bounds.top() + bounds.height / 2.0);
        gesture(&mut s, edge, &[]);
        assert!(s.marks.len() == 1 && s.selected() == Some(frame) && changes(&mut s) == 0, "a click on a frame selects and writes nothing");
        let before = s.marks[0].points[0];
        gesture(&mut s, edge, &[p(edge.x + 30.0, edge.y + 20.0)]);
        assert!(changes(&mut s) == 1 && s.marks[0].points[0] != before, "dragging a frame by its outline moves it once");
    }

    #[test]
    fn zoom_and_render() {
        let mut s = surface();
        s.size = (200.0, 150.0);
        s.zoom_by_notches(120.0 * 10.0, Pt::new(100.0, 75.0));
        assert_eq!(s.view_scale(), Some(1.0));
        s.zoom_by_notches(-120.0 * 30.0, Pt::new(100.0, 75.0));
        assert_eq!(s.view_scale(), None);
        s.tool = EditorTool::Blur;
        gesture(&mut s, Pt::new(20.0, 20.0), &[Pt::new(80.0, 80.0)]);
        let pixmap = s.render(1.5);
        assert_eq!((pixmap.width(), pixmap.height()), (300, 225));
    }
}
