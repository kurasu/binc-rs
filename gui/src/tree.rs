use crate::app::{Application, GuiAction, person_color, person_name};
use crate::comments::show_comment_count;
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_repo::View;
use eframe::egui::StrokeKind::Inside;
use eframe::egui::{
    CursorIcon, DragAndDrop, Frame, Id, InnerResponse, LayerId, Order, Sense, Ui, UiBuilder,
};
use eframe::{egui, emath};

enum DragDropPayload {
    WithNode(NodeId),
}

/// A mark for everyone else who has selected a node
pub(crate) fn show_people(ui: &mut Ui, app: &Application, node: NodeId) {
    for person in app.people_at(node) {
        ui.colored_label(person_color(person), "👤")
            .on_hover_text(person_name(person));
    }
}

pub struct NodeTree {
    root_node: NodeId,
}

impl Default for NodeTree {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeTree {
    pub fn new() -> Self {
        NodeTree {
            root_node: NodeId::ROOT_NODE,
        }
    }

    pub fn create_tree(
        &self,
        ui: &mut Ui,
        app: &mut Application,
        on_action: &mut impl FnMut(GuiAction),
    ) {
        self.create_node(ui, app, self.root_node, 0, on_action)
    }

    fn create_node(
        &self,
        ui: &mut Ui,
        app: &Application,
        node_id: NodeId,
        index_in_parent: usize,
        on_action: &mut impl FnMut(GuiAction),
    ) {
        let node = app.get(node_id).expect("");
        let node_name = self.get_label(app.view(), node, index_in_parent);

        let id = ui.make_persistent_id(node_id);
        let id2 = ui.make_persistent_id(node_id.index() + 100000000);
        let id3 = ui.make_persistent_id(node_id.index() + 200000000);
        let has_children = !node.children.is_empty();
        let is_expanded = app.is_node_expanded(node_id);

        let icon = match has_children {
            true => match is_expanded {
                true => "⏷",
                false => "⏵",
            },
            false => "▪",
        };

        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                self.dnd_area(
                    ui,
                    app,
                    node,
                    index_in_parent,
                    DragDropPayload::WithNode(node_id),
                    on_action,
                    |ui| {
                        Self::node_frame(ui, app.ui.selected_node == Some(node_id)).show(
                            ui,
                            |ui| {
                                ui.label(icon);
                                ui.label(node_name);
                                show_comment_count(ui, app, node_id);
                                show_people(ui, app, node_id);
                            },
                        );
                    },
                );

                let mut square_rect = ui.min_rect();
                square_rect.set_width(square_rect.height());
                if ui.interact(square_rect, id, Sense::click()).clicked() {
                    on_action(GuiAction::SetNodeExpanded {
                        node: node_id,
                        expanded: !is_expanded,
                    });
                }

                let mut drag_rect = ui.min_rect();
                drag_rect.set_left(square_rect.right());
                let response = ui.interact(drag_rect, id3, Sense::click());
                if response.clicked() {
                    on_action(GuiAction::SelectNode { node: node_id });
                }

                response.context_menu(|ui| {
                    Self::context_menu(app, node, on_action, node_id, ui);
                });
            });

            if has_children && is_expanded {
                ui.indent(id2, |ui| {
                    ui.vertical(|ui| {
                        let children = &app.get(node_id).expect("").children;
                        for (index, child_id) in children.iter().enumerate() {
                            self.create_node(ui, app, *child_id, index, on_action);
                        }
                    });
                });
            }
        });
    }

    fn node_frame(ui: &Ui, selected: bool) -> Frame {
        if selected {
            Frame::default()
                .fill(ui.visuals().selection.bg_fill)
                .corner_radius(4.0)
                .inner_margin(4.0)
        } else {
            Frame::new().inner_margin(4.0)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dnd_area<R>(
        &self,
        ui: &mut Ui,
        app: &Application,
        node: &Node,
        index_in_parent: usize,
        payload: DragDropPayload,
        on_action: &mut impl FnMut(GuiAction),
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<R> {
        let node_id = node.id;
        let id = Id::new(node_id);
        let is_self_being_dragged = ui.ctx().is_being_dragged(id);

        if is_self_being_dragged && ui.ctx().input(|i| i.pointer.is_decidedly_dragging()) {
            DragAndDrop::set_payload(ui.ctx(), payload);

            // Paint the body to a new layer:
            let layer_id = LayerId::new(Order::Tooltip, id);
            let InnerResponse { inner, response } =
                ui.scope_builder(UiBuilder::new().layer_id(layer_id), add_contents);

            if let Some(pointer_pos) = ui.ctx().pointer_interact_pos() {
                let delta = pointer_pos - response.rect.left_center();
                ui.ctx()
                    .transform_layer_shapes(layer_id, emath::TSTransform::from_translation(delta));
            }

            InnerResponse::new(inner, response)
        } else {
            let InnerResponse { inner, response } = ui.scope(add_contents);

            if let (Some(pointer), Some(hovered_payload)) = (
                ui.input(|i| i.pointer.interact_pos()),
                response.dnd_hover_payload::<DragDropPayload>(),
            ) {
                let rect = response.rect;
                let edge_margin = 4f32;
                let y1 = rect.top() + edge_margin;
                let y2 = rect.bottom() - edge_margin;

                let allowed = match hovered_payload.as_ref() {
                    DragDropPayload::WithNode(hovered_node_id) => {
                        // Don't allow dropping onto self or children of self:
                        !app.view().nodes().is_in_subtree(node_id, *hovered_node_id)
                    }
                };

                // Preview insertion:
                let visuals = &ui.ctx().style().visuals;
                let color = if allowed {
                    visuals.text_color()
                } else {
                    visuals.error_fg_color
                };
                let stroke = egui::Stroke::new(1.0_f32, color);
                let (target, insert_idx) = if let Some(parent_id) = node.parent
                    && pointer.y < y1
                {
                    // Above us
                    ui.painter().hline(rect.x_range(), rect.top(), stroke);
                    (parent_id, index_in_parent)
                } else if let Some(parent_id) = node.parent
                    && pointer.y >= y2
                {
                    // Below us
                    ui.painter().hline(rect.x_range(), rect.bottom(), stroke);
                    (parent_id, index_in_parent + 1)
                } else {
                    // On us. The root has nothing above or below it.
                    ui.painter().rect_stroke(rect, 2, stroke, Inside);
                    (node_id, node.children.len())
                };

                if allowed
                    && let Some(dragged_payload) = response.dnd_release_payload::<DragDropPayload>()
                {
                    // The user dropped onto this item.
                    let d = dragged_payload.as_ref();
                    match d {
                        DragDropPayload::WithNode(node) => {
                            on_action(GuiAction::MoveNode {
                                node: *node,
                                new_parent: target,
                                index_in_new_parent: insert_idx,
                            });
                        }
                    };
                }
            }

            // Check for drags:
            let dnd_response = ui
                .interact(response.rect, id, Sense::drag())
                .on_hover_cursor(CursorIcon::Grab);

            InnerResponse::new(inner, dnd_response | response)
        }
    }

    fn context_menu(
        app: &Application,
        node: &Node,
        on_action: &mut impl FnMut(GuiAction),
        node_id: NodeId,
        ui: &mut Ui,
    ) {
        if ui.button("Add child node").clicked() {
            on_action(GuiAction::AddNode {
                parent: node_id,
                index: node.children.len(),
            });
            ui.close_menu()
        }
        if ui.button("Delete").clicked() {
            on_action(GuiAction::RemoveNode { node: node_id });
            ui.close_menu()
        }
        for tag in node.tags.iter() {
            ui.label(app.view().tag_name(*tag));
        }
    }

    fn get_label(&self, view: &View, node: &Node, index_in_parent: usize) -> String {
        let name = node.get_name();
        let type_id = node.get_type();
        let type_name = view.type_name(type_id);

        if let Some(name) = name {
            if let Some(_t) = type_id {
                return format!("{}: [{}] {}", index_in_parent, type_name, name);
            } else {
                return format!("{}: {}", index_in_parent, name);
            }
        }

        if let Some(_t) = type_id {
            return format!("{}: [{}]", index_in_parent, type_name);
        }

        format!("{}: ID{}", index_in_parent, node.id.index())
    }
}
