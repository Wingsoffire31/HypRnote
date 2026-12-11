// Imports
use super::{ModifyState, ResizeCorner, Selector, SelectorState};
use crate::WidgetFlags;
use crate::engine::EngineViewMut;
use crate::pens::PenBehaviour;
use crate::pens::pensconfig::selectorconfig::SelectorStyle;
use crate::snap::SnapCorner;
use crate::store::StrokeKey;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use p2d::query::PointQuery;
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::ext::{AabbExt, Vector2Ext};
use rnote_compose::penevent::{KeyboardKey, ModifierKey, PenProgress};
use rnote_compose::penpath::Element;
use std::collections::HashSet;
use std::time::Instant;

impl Selector {
    pub(super) fn handle_pen_event_down(
        &mut self,
        element: Element,
        modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let event_result = match &mut self.state {
            SelectorState::Idle => {
                // Deselect on start
                let selection_keys = engine_view.store.selection_keys_as_rendered();
                if !selection_keys.is_empty() {
                    engine_view.store.set_selected_keys(&selection_keys, false);
                    widget_flags.store_modified = true;
                }

                self.state = SelectorState::Selecting {
                    path: vec![element],
                };

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            SelectorState::Selecting { path } => {
                Self::add_to_select_path(
                    engine_view.config.pens_config.selector_config.style,
                    path,
                    element,
                );
                // possibly nudge camera
                widget_flags |= engine_view
                    .camera
                    .nudge_w_pos(element.pos, engine_view.document);
                widget_flags |= engine_view
                    .document
                    .expand_autoexpand(engine_view.camera, engine_view.store);
                engine_view.store.regenerate_rendering_in_viewport_threaded(
                    engine_view.tasks_tx.clone(),
                    false,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
            SelectorState::ModifySelection {
                modify_state,
                selection,
                selection_bounds,
            } => {
                let mut progress = PenProgress::InProgress;

                match modify_state {
                    ModifyState::Idle => {
                        // If we click on another, not-already selected stroke while in separate style or
                        // while pressing Shift, we add it to the selection
                        let key_to_add = engine_view
                            .store
                            .stroke_hitboxes_contain_coord(
                                engine_view.camera.viewport(),
                                element.pos,
                            )
                            .pop();

                        if (modifier_keys.contains(&ModifierKey::KeyboardShift))
                            && key_to_add
                                .and_then(|key| engine_view.store.selected(key).map(|s| !s))
                                .unwrap_or(false)
                        {
                            let key_to_add = key_to_add.unwrap();
                            engine_view.store.set_selected(key_to_add, true);
                            selection.push(key_to_add);
                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                        } else if let Some((stroke_key, handle_index)) = (selection.len() == 1)
                            .then_some(selection[0])
                            .and_then(|key| {
                                let crate::strokes::Stroke::ShapeStroke(ss) =
                                    engine_view.store.get_stroke_ref(key)?
                                else {
                                    return None;
                                };
                                let hit_r = 10.0 / engine_view.camera.total_zoom().max(0.1);
                                Self::shape_edit_handles(&ss.shape, Some(ss.style.stroke_width()))
                                    .into_iter()
                                    .enumerate()
                                    .filter(|(_, pt)| (*pt - element.pos).length() <= hit_r)
                                    .min_by(|(_, a), (_, b)| {
                                        (*a - element.pos)
                                            .length_squared()
                                            .total_cmp(&(*b - element.pos).length_squared())
                                    })
                                    .map(|(idx, _)| (key, idx))
                            })
                        {
                            *modify_state = ModifyState::EditShapeHandle {
                                stroke_key,
                                handle_index,
                            };
                        } else if Self::rotate_node_sphere(*selection_bounds, engine_view.camera)
                            .contains_local_point(element.pos)
                        {
                            // clicking on the rotate node
                            let rotation_angle = {
                                let vec = element.pos - selection_bounds.center();
                                Vector2::X.angle_to(vec)
                            };

                            *modify_state = ModifyState::Rotate {
                                rotation_center: selection_bounds.center(),
                                start_rotation_angle: rotation_angle,
                                current_rotation_angle: rotation_angle,
                            };
                            // clicking on one of the resize nodes at the corners
                        } else if Self::resize_node_bounds(
                            ResizeCorner::TopLeft,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::TopLeft,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::TopRight,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::TopRight,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::BottomLeft,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::BottomLeft,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if Self::resize_node_bounds(
                            ResizeCorner::BottomRight,
                            *selection_bounds,
                            engine_view.camera,
                        )
                        .contains_local_point(element.pos)
                        {
                            *modify_state = ModifyState::Resize {
                                from_corner: ResizeCorner::BottomRight,
                                start_bounds: *selection_bounds,
                                start_pos: element.pos,
                                last_rendered_bounds: *selection_bounds,
                            }
                        } else if engine_view.config.pens_config.selector_config.style
                            == SelectorStyle::Single
                            && key_to_add
                                .and_then(|key| engine_view.store.selected(key).map(|s| !s))
                                .unwrap_or(false)
                        {
                            // defer the [SelectorStyle::Single] after checking whether we are
                            // clicking on a selection node
                            let key_to_add = key_to_add.unwrap();
                            engine_view.store.set_selected(key_to_add, true);
                            selection.push(key_to_add);
                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                        } else if selection_bounds.contains_local_point(element.pos) {
                            let snap_corner =
                                SnapCorner::determine_from_bounds(*selection_bounds, element.pos);

                            // clicking inside the selection bounds, triggering translation
                            *modify_state = ModifyState::Translate {
                                start_pos: element.pos,
                                start_bounds: *selection_bounds,
                                current_pos: element.pos,
                                snap_corner,
                            };
                        } else {
                            // when clicking outside the selection bounds, reset
                            engine_view.store.set_selected_keys(selection, false);
                            self.state = SelectorState::Idle;

                            progress = PenProgress::Finished;
                        }
                    }
                    ModifyState::Translate {
                        start_pos,
                        start_bounds,
                        current_pos,
                        snap_corner,
                    } => {
                        let raw_target_bounds =
                            start_bounds.translate(element.pos - *start_pos);
                        let (snap_delta, guides) =
                            if modifier_keys.contains(&ModifierKey::KeyboardAlt) {
                                (Vector2::ZERO, Vec::new())
                            } else {
                                let threshold = 8.0 / engine_view.camera.total_zoom().max(0.1);
                                crate::snap::snap_translation_to_store(
                                    engine_view.store,
                                    selection,
                                    raw_target_bounds,
                                    engine_view.camera.viewport(),
                                    threshold,
                                )
                            };

                        let has_x_guide =
                            guides.iter().any(|g| (g.start.x - g.end.x).abs() < 1e-6);
                        let has_y_guide =
                            guides.iter().any(|g| (g.start.y - g.end.y).abs() < 1e-6);
                        let target_bounds = if has_x_guide && has_y_guide {
                            raw_target_bounds.translate(snap_delta)
                        } else {
                            let snap_corner_pos = match snap_corner {
                                SnapCorner::TopLeft => raw_target_bounds.mins,
                                SnapCorner::TopRight => {
                                    Vector2::new(raw_target_bounds.maxs[0], raw_target_bounds.mins[1])
                                }
                                SnapCorner::BottomLeft => {
                                    Vector2::new(raw_target_bounds.mins[0], raw_target_bounds.maxs[1])
                                }
                                SnapCorner::BottomRight => raw_target_bounds.maxs,
                            };
                            let doc_snap = engine_view
                                .document
                                .snap_position(snap_corner_pos, engine_view.config)
                                - snap_corner_pos;
                            let effective_delta = Vector2::new(
                                if has_x_guide { snap_delta.x } else { doc_snap.x },
                                if has_y_guide { snap_delta.y } else { doc_snap.y },
                            );
                            raw_target_bounds.translate(effective_delta)
                        };

                        if self.alignment_guides != guides {
                            self.alignment_guides = guides;
                            widget_flags.redraw = true;
                        }

                        let offset = target_bounds.mins - selection_bounds.mins;
                        if offset.length()
                            > Self::TRANSLATE_OFFSET_THRESHOLD / engine_view.camera.total_zoom()
                        {
                            // move selection
                            engine_view.store.translate_strokes(selection, offset);
                            engine_view
                                .store
                                .translate_strokes_images(selection, offset);
                            *selection_bounds = selection_bounds.translate(offset);
                            *current_pos = element.pos;
                        }

                        // possibly nudge camera
                        widget_flags |= engine_view
                            .camera
                            .nudge_w_pos(element.pos, engine_view.document);
                        widget_flags |= engine_view
                            .document
                            .expand_autoexpand(engine_view.camera, engine_view.store);
                        engine_view.store.regenerate_rendering_in_viewport_threaded(
                            engine_view.tasks_tx.clone(),
                            false,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );
                    }
                    ModifyState::Rotate {
                        rotation_center,
                        start_rotation_angle: _,
                        current_rotation_angle,
                    } => {
                        let new_rotation_angle = {
                            let vec = element.pos - *rotation_center;
                            Vector2::X.angle_to(vec)
                        };
                        let angle_delta = new_rotation_angle - *current_rotation_angle;

                        if angle_delta.abs() > Self::ROTATE_ANGLE_THRESHOLD {
                            engine_view.store.rotate_strokes(
                                selection,
                                angle_delta,
                                *rotation_center,
                            );
                            engine_view.store.rotate_strokes_images(
                                selection,
                                angle_delta,
                                *rotation_center,
                            );

                            if let Some(new_bounds) =
                                engine_view.store.bounds_for_strokes(selection)
                            {
                                *selection_bounds = new_bounds;
                            }
                            *current_rotation_angle = new_rotation_angle;
                        }
                    }
                    ModifyState::Resize {
                        from_corner,
                        start_bounds,
                        start_pos,
                        last_rendered_bounds,
                    } => {
                        let lock_aspectratio = engine_view
                            .config
                            .pens_config
                            .selector_config
                            .resize_lock_aspectratio
                            || modifier_keys.contains(&ModifierKey::KeyboardCtrl);
                        let snap_corner_pos = match from_corner {
                            ResizeCorner::TopLeft => start_bounds.mins,
                            ResizeCorner::TopRight => {
                                Vector2::new(start_bounds.maxs[0], start_bounds.mins[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(start_bounds.mins[0], start_bounds.maxs[1])
                            }
                            ResizeCorner::BottomRight => start_bounds.maxs,
                        };
                        let pivot = match from_corner {
                            ResizeCorner::TopLeft => start_bounds.maxs,
                            ResizeCorner::TopRight => {
                                Vector2::new(start_bounds.mins[0], start_bounds.maxs[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(start_bounds.maxs[0], start_bounds.mins[1])
                            }
                            ResizeCorner::BottomRight => start_bounds.mins,
                        };
                        let mut offset_to_start = element.pos - *start_pos;
                        if !lock_aspectratio {
                            offset_to_start = engine_view.document.snap_position(
                                snap_corner_pos + offset_to_start,
                                engine_view.config,
                            ) - snap_corner_pos;
                        }
                        offset_to_start = match from_corner {
                            ResizeCorner::TopLeft => -offset_to_start,
                            ResizeCorner::TopRight => {
                                Vector2::new(offset_to_start[0], -offset_to_start[1])
                            }
                            ResizeCorner::BottomLeft => {
                                Vector2::new(-offset_to_start[0], offset_to_start[1])
                            }
                            ResizeCorner::BottomRight => offset_to_start,
                        };
                        if lock_aspectratio {
                            let start_extents = start_bounds.extents();
                            let start_mean = start_extents.mean();
                            if start_mean > 1e-6 {
                                let offset_mean = offset_to_start.mean();
                                offset_to_start = start_extents * (offset_mean / start_mean);
                            }
                        }
                        let min_extents =
                            Vector2::splat(2.) / engine_view.camera.total_zoom().max(0.01);
                        let sel_extents = selection_bounds.extents();
                        let target_extents =
                            (start_bounds.extents() + offset_to_start).maxs(&min_extents);
                        let scale = Vector2::new(
                            if sel_extents[0] > 1e-6 {
                                target_extents[0] / sel_extents[0]
                            } else {
                                1.0
                            },
                            if sel_extents[1] > 1e-6 {
                                target_extents[1] / sel_extents[1]
                            } else {
                                1.0
                            },
                        );

                        // resize strokes
                        engine_view
                            .store
                            .scale_strokes_with_pivot(selection, scale, pivot);
                        engine_view
                            .store
                            .scale_strokes_images_with_pivot(selection, scale, pivot);
                        *selection_bounds = selection_bounds
                            .translate(-pivot)
                            .scale_non_uniform(scale)
                            .translate(pivot);

                        // possibly nudge camera
                        widget_flags |= engine_view
                            .camera
                            .nudge_w_pos(element.pos, engine_view.document);
                        widget_flags |= engine_view
                            .document
                            .expand_autoexpand(engine_view.camera, engine_view.store);

                        // Rerender but based on some conditions
                        const RERENDER_BOUNDS_FACTOR: f64 = 1.5;
                        let last_ext = last_rendered_bounds.extents();
                        let sel_ext = selection_bounds.extents();
                        let last_rendered_bounds_scale = Vector2::new(
                            if last_ext[0] > 1e-6 {
                                sel_ext[0] / last_ext[0]
                            } else {
                                1.0
                            },
                            if last_ext[1] > 1e-6 {
                                sel_ext[1] / last_ext[1]
                            } else {
                                1.0
                            },
                        );

                        if last_rendered_bounds_scale[0] < 1. / RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[0] > RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[1] < 1. / RERENDER_BOUNDS_FACTOR
                            || last_rendered_bounds_scale[1] > RERENDER_BOUNDS_FACTOR
                        {
                            let selection_in_viewport: Vec<StrokeKey> = engine_view
                                .store
                                .filter_keys_intersecting_bounds::<&Vec<StrokeKey>>(
                                    selection,
                                    engine_view.camera.viewport(),
                                )
                                .copied()
                                .collect();
                            engine_view.store.regenerate_rendering_for_strokes(
                                &selection_in_viewport,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                            *last_rendered_bounds = *selection_bounds;
                        }
                    }
                    ModifyState::EditShapeHandle {
                        stroke_key,
                        handle_index,
                    } => {
                        let snap_radius = 12.0 / engine_view.camera.total_zoom().max(0.1);
                        let shift_held = modifier_keys.contains(&ModifierKey::KeyboardShift);
                        let snapped_pos = crate::snap::find_snap_point(
                            engine_view.store,
                            Some(*stroke_key),
                            element.pos,
                            snap_radius,
                        )
                        .map(|t| t.pos);
                        if let Some(crate::strokes::Stroke::ShapeStroke(ss)) =
                            engine_view.store.get_stroke_mut(*stroke_key)
                        {
                            Selector::apply_shape_handle_drag(
                                &mut ss.shape,
                                *handle_index,
                                snapped_pos.unwrap_or(element.pos),
                                shift_held,
                            );
                        }
                        engine_view.store.update_geometry_for_stroke(*stroke_key);
                        engine_view.store.regenerate_rendering_for_stroke_threaded(
                            engine_view.tasks_tx.clone(),
                            *stroke_key,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );
                        if let Some(new_bounds) = engine_view.store.bounds_for_strokes(selection) {
                            *selection_bounds = new_bounds;
                        }
                    }
                }

                widget_flags.store_modified = true;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress,
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_up(
        &mut self,
        element: Element,
        _modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let event_result = match &mut self.state {
            SelectorState::Idle => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { path } => {
                let mut progress = PenProgress::Finished;

                let new_selection = match engine_view.config.pens_config.selector_config.style {
                    SelectorStyle::Polygon => {
                        if path.len() >= 3 {
                            engine_view
                                .store
                                .strokes_hitboxes_contained_in_path_polygon(
                                    path,
                                    engine_view.camera.viewport(),
                                )
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::Rectangle => {
                        if let Some(first) = path.first()
                            && let Some(last) = path.last()
                        {
                            let aabb = Aabb::new_positive(first.pos, last.pos);
                            engine_view.store.strokes_hitboxes_contained_in_aabb(
                                aabb,
                                engine_view.camera.viewport(),
                            )
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::Single => {
                        if let Some(key) = path.last().and_then(|last| {
                            engine_view
                                .store
                                .stroke_hitboxes_contain_coord(
                                    engine_view.camera.viewport(),
                                    last.pos,
                                )
                                .pop()
                        }) {
                            vec![key]
                        } else {
                            vec![]
                        }
                    }
                    SelectorStyle::IntersectingPath => {
                        if path.len() >= 3 {
                            engine_view.store.strokes_hitboxes_intersect_path(
                                path,
                                engine_view.camera.viewport(),
                            )
                        } else {
                            vec![]
                        }
                    }
                };

                if !new_selection.is_empty() {
                    engine_view.store.set_selected_keys(&new_selection, true);

                    widget_flags.store_modified = true;
                    widget_flags.deselect_color_setters = true;

                    progress = PenProgress::InProgress;
                }

                widget_flags |= self.update_state(engine_view);

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress,
                }
            }
            SelectorState::ModifySelection {
                modify_state,
                selection,
                selection_bounds,
            } => {
                match modify_state {
                    ModifyState::Translate { .. }
                    | ModifyState::Rotate { .. }
                    | ModifyState::Resize { .. }
                    | ModifyState::EditShapeHandle { .. } => {
                        engine_view.store.update_geometry_for_strokes(selection);
                        widget_flags |= engine_view
                            .document
                            .resize_autoexpand(engine_view.store, engine_view.camera);
                        engine_view.store.regenerate_rendering_in_viewport_threaded(
                            engine_view.tasks_tx.clone(),
                            false,
                            engine_view.camera.viewport(),
                            engine_view.camera.image_scale(),
                        );

                        if let Some(new_bounds) = engine_view.store.bounds_for_strokes(selection) {
                            *selection_bounds = new_bounds;
                        }
                        // We would need to update bounds held in the modify state, but since we transition into either
                        // the up or hover state anyway that is not actually needed.

                        widget_flags |= engine_view.store.record(Instant::now());
                        widget_flags.store_modified = true;
                    }
                    _ => {}
                }

                if !self.alignment_guides.is_empty() {
                    self.alignment_guides.clear();
                    widget_flags.redraw = true;
                }
                *modify_state = ModifyState::Idle;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_proximity(
        &mut self,
        element: Element,
        _modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = Some(element.pos);

        let event_result = match &mut self.state {
            SelectorState::Idle => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { .. } => EventResult {
                handled: true,
                propagate: EventPropagation::Stop,
                progress: PenProgress::InProgress,
            },
            SelectorState::ModifySelection {
                modify_state,
                selection,
                ..
            } => {
                if !matches!(modify_state, ModifyState::Idle) {
                    engine_view.store.update_geometry_for_strokes(selection);
                    engine_view.store.regenerate_rendering_in_viewport_threaded(
                        engine_view.tasks_tx.clone(),
                        false,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );
                    widget_flags |= engine_view.store.record(Instant::now());
                    widget_flags.redraw = true;
                    if !self.alignment_guides.is_empty() {
                    self.alignment_guides.clear();
                    widget_flags.redraw = true;
                }
                *modify_state = ModifyState::Idle;
                }

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::InProgress,
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_keypressed(
        &mut self,
        keyboard_key: KeyboardKey,
        modifier_keys: HashSet<ModifierKey>,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = None;
        self.alignment_guides.clear();

        let event_result = match &mut self.state {
            SelectorState::Idle => match keyboard_key {
                KeyboardKey::Unicode('a') => {
                    if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        self.select_all(engine_view, &mut widget_flags);

                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        }
                    } else {
                        EventResult {
                            handled: false,
                            propagate: EventPropagation::Proceed,
                            progress: PenProgress::InProgress,
                        }
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            SelectorState::Selecting { .. } => match keyboard_key {
                KeyboardKey::Unicode('a') => {
                    if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        self.select_all(engine_view, &mut widget_flags);

                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        }
                    } else {
                        EventResult {
                            handled: false,
                            propagate: EventPropagation::Proceed,
                            progress: PenProgress::InProgress,
                        }
                    }
                }
                _ => EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::InProgress,
                },
            },
            SelectorState::ModifySelection { selection, .. } => {
                match keyboard_key {
                    KeyboardKey::Unicode('a') => {
                        if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                            self.select_all(engine_view, &mut widget_flags);

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            EventResult {
                                handled: false,
                                propagate: EventPropagation::Proceed,
                                progress: PenProgress::InProgress,
                            }
                        }
                    }
                    KeyboardKey::Unicode('d') => {
                        //Duplicate selection
                        if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                            let duplicated = engine_view.store.duplicate_selection();
                            engine_view.store.update_geometry_for_strokes(&duplicated);
                            engine_view.store.regenerate_rendering_for_strokes_threaded(
                                engine_view.tasks_tx.clone(),
                                &duplicated,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );

                            widget_flags |= engine_view.store.record(Instant::now());
                            widget_flags.resize = true;
                            widget_flags.store_modified = true;

                            widget_flags |= self.update_state(engine_view);

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        } else {
                            EventResult {
                                handled: false,
                                propagate: EventPropagation::Proceed,
                                progress: PenProgress::InProgress,
                            }
                        }
                    }
                    KeyboardKey::Delete | KeyboardKey::BackSpace => {
                        engine_view.store.set_trashed_keys(selection, true);
                        widget_flags |= super::cancel_selection(selection, engine_view);
                        self.state = SelectorState::Idle;
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::Finished,
                        }
                    }
                    KeyboardKey::Escape => {
                        widget_flags |= super::cancel_selection(selection, engine_view);
                        self.state = SelectorState::Idle;
                        EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::Finished,
                        }
                    }
                    _ => EventResult {
                        handled: false,
                        propagate: EventPropagation::Proceed,
                        progress: PenProgress::InProgress,
                    },
                }
            }
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_text(
        &mut self,
        _text: String,
        _now: Instant,
        _engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let widget_flags = WidgetFlags::default();
        self.pos = None;
        self.alignment_guides.clear();

        let event_result = match &mut self.state {
            SelectorState::Idle => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
            SelectorState::ModifySelection { .. } => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::InProgress,
            },
        };

        (event_result, widget_flags)
    }

    pub(super) fn handle_pen_event_cancel(
        &mut self,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        self.pos = None;
        self.alignment_guides.clear();

        let event_result = match &mut self.state {
            SelectorState::Idle => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            SelectorState::Selecting { .. } => {
                self.state = SelectorState::Idle;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            SelectorState::ModifySelection { selection, .. } => {
                widget_flags |= super::cancel_selection(selection, engine_view);
                self.state = SelectorState::Idle;
                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
        };

        (event_result, widget_flags)
    }
}
