//! Builds the Excalidraw scene (`.excalidraw` JSON) for a task dependency graph.

use pwf_client::task::{TaskDag, TaskDagNode};
use pwf_models::settings::{RgbColor, TaskStatusColors};
use serde::Serialize;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use super::layout::{Layout, LayoutEdge, LayoutInput, LayoutNode, Point, Size, layout_graph};
use crate::task::dag::{
    NodeFieldChoice,
    label::{DEPTH_LIMIT_LABEL, annotated_label, task_label},
};

/// Excalidraw's monospace family, Cascadia, so a label's width follows its column count.
const FONT_FAMILY_MONOSPACE: u8 = 3;
const FONT_SIZE_PX: u32 = 20;
const LINE_HEIGHT_RATIO: f64 = 1.25;
const COLUMN_WIDTH_PX: u32 = 12;
const LINE_HEIGHT_PX: u32 = 25;
const LABEL_COLUMN_COUNT_MAX: usize = 28;
const LABEL_PADDING_HORIZONTAL_PX: u32 = 16;
const LABEL_PADDING_VERTICAL_PX: u32 = 12;
const NODE_WIDTH_MIN_PX: u32 = 120;
const NODE_FILL_TINT_PERCENT: u32 = 25;
const ARROW_GAP_PX: u32 = 8;
const INK_COLOR: &str = "#1e1e1e";
const TRANSPARENT_COLOR: &str = "transparent";
const ROUNDNESS_ADAPTIVE_RADIUS: u8 = 3;

/// Renders the scene as pretty-printed JSON without a trailing newline.
pub(super) fn render_scene(
    task_dag: &TaskDag,
    node_field: Option<NodeFieldChoice>,
    task_status_colors: TaskStatusColors,
) -> serde_json::Result<String> {
    let layout_input = layout_input(task_dag, node_field, task_status_colors);
    let layout = layout_graph(&layout_input);
    serde_json::to_string_pretty(&SceneFile::new(build_elements(&layout_input, &layout)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeStyle {
    Task { color: RgbColor, root: bool },
    Placeholder,
}

#[derive(Debug, PartialEq, Eq)]
struct NodeText {
    lines: Vec<String>,
    label: String,
    size: Size,
}

#[derive(Debug, PartialEq, Eq)]
struct SceneNode {
    text: NodeText,
    style: NodeStyle,
}

fn layout_input(
    task_dag: &TaskDag,
    node_field: Option<NodeFieldChoice>,
    task_status_colors: TaskStatusColors,
) -> LayoutInput<SceneNode> {
    let nodes = task_dag
        .nodes()
        .iter()
        .enumerate()
        .map(|(node_index, node)| {
            let (label, style) = match node {
                TaskDagNode::Task { id, title, status } => (
                    task_label(id.to_string(), *status, title, node_field),
                    NodeStyle::Task {
                        color: task_status_colors.color_by_status(*status),
                        root: id == task_dag.root_id(),
                    },
                ),
                TaskDagNode::Missing { id } => (
                    annotated_label(id.to_string(), "missing"),
                    NodeStyle::Placeholder,
                ),
                TaskDagNode::Unavailable { id } => (
                    annotated_label(id.to_string(), "unavailable"),
                    NodeStyle::Placeholder,
                ),
                TaskDagNode::DepthLimit => (DEPTH_LIMIT_LABEL.to_string(), NodeStyle::Placeholder),
            };
            let text = NodeText::new(label);
            LayoutNode {
                key: node_key(task_dag, node_index),
                size: text.box_size(),
                payload: SceneNode { text, style },
            }
        })
        .collect();
    let edges = task_dag.edges().iter().map(|edge| LayoutEdge {
        source: edge.blocker_node_index,
        target: edge.dependent_node_index,
    });
    LayoutInput::new(nodes, edges)
}

/// A task's ID, or for a depth-limit marker the IDs it blocks and is blocked by, so the key
/// does not depend on the order the server returned nodes in.
fn node_key(task_dag: &TaskDag, node_index: usize) -> String {
    if let Some(id) = task_dag.nodes()[node_index].task_id() {
        return id.to_string();
    }
    let neighbor_key = |neighbor_index: usize| {
        task_dag.nodes()[neighbor_index]
            .task_id()
            .map_or_else(|| "depth-limit".to_string(), ToString::to_string)
    };
    let mut blocker_keys: Vec<String> = Vec::new();
    let mut dependent_keys: Vec<String> = Vec::new();
    for edge in task_dag.edges() {
        if edge.dependent_node_index == node_index {
            blocker_keys.push(neighbor_key(edge.blocker_node_index));
        }
        if edge.blocker_node_index == node_index {
            dependent_keys.push(neighbor_key(edge.dependent_node_index));
        }
    }
    blocker_keys.sort();
    dependent_keys.sort();
    format!(
        "depth-limit:{}>{}",
        blocker_keys.join(","),
        dependent_keys.join(",")
    )
}

impl NodeText {
    fn new(label: String) -> Self {
        let lines = wrap_label(&label);
        let column_count = lines.iter().map(|line| line.width()).max().unwrap_or(0);
        let size = Size {
            width: COLUMN_WIDTH_PX * to_u32(column_count),
            height: LINE_HEIGHT_PX * to_u32(lines.len()),
        };
        Self { lines, label, size }
    }

    fn box_size(&self) -> Size {
        Size {
            width: (self.size.width + 2 * LABEL_PADDING_HORIZONTAL_PX).max(NODE_WIDTH_MIN_PX),
            height: self.size.height + 2 * LABEL_PADDING_VERTICAL_PX,
        }
    }
}

/// Wraps greedily at spaces to [`LABEL_COLUMN_COUNT_MAX`] display columns, breaking a longer
/// word at the limit.
fn wrap_label(label: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_column_count = 0;
    for word in label.split(' ').filter(|word| !word.is_empty()) {
        let word_column_count = word.width();
        if line_column_count > 0
            && line_column_count + 1 + word_column_count <= LABEL_COLUMN_COUNT_MAX
        {
            line.push(' ');
            line.push_str(word);
            line_column_count += 1 + word_column_count;
            continue;
        }
        if line_column_count > 0 {
            lines.push(std::mem::take(&mut line));
            line_column_count = 0;
        }
        for character in word.chars() {
            let character_column_count = character.width().unwrap_or(0);
            if line_column_count + character_column_count > LABEL_COLUMN_COUNT_MAX {
                lines.push(std::mem::take(&mut line));
                line_column_count = 0;
            }
            line.push(character);
            line_column_count += character_column_count;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn build_elements(layout_input: &LayoutInput<SceneNode>, layout: &Layout) -> Vec<Element> {
    let nodes = layout_input.nodes();
    let edge_ids: Vec<String> = layout_input
        .edges()
        .iter()
        .map(|edge| format!("edge:{}>{}", nodes[edge.source].key, nodes[edge.target].key))
        .collect();
    let mut arrow_ids_by_node: Vec<Vec<&str>> = vec![Vec::new(); nodes.len()];
    for (edge, edge_id) in layout_input.edges().iter().zip(&edge_ids) {
        arrow_ids_by_node[edge.source].push(edge_id);
        arrow_ids_by_node[edge.target].push(edge_id);
    }

    let mut elements = Vec::with_capacity(2 * nodes.len() + edge_ids.len());
    for node_index in layout.node_order() {
        let node = &nodes[*node_index];
        let placement = layout.node_placements()[*node_index];
        let node_id = format!("node:{}", node.key);
        let label_id = format!("label:{}", node.key);
        let mut arrow_ids = arrow_ids_by_node[*node_index].clone();
        arrow_ids.sort_unstable();
        let mut bound_elements = vec![BoundElement {
            kind: "text",
            id: label_id.clone(),
        }];
        bound_elements.extend(arrow_ids.into_iter().map(|arrow_id| BoundElement {
            kind: "arrow",
            id: arrow_id.to_string(),
        }));

        let style = match node.payload.style {
            NodeStyle::Task { color, root } => ElementStyle {
                stroke_color: hex_color(color),
                background_color: hex_color(tint(color)),
                stroke_style: StrokeStyle::Solid,
                roundness: root.then_some(Roundness {
                    kind: ROUNDNESS_ADAPTIVE_RADIUS,
                }),
            },
            NodeStyle::Placeholder => ElementStyle {
                stroke_style: StrokeStyle::Dashed,
                ..ElementStyle::ink()
            },
        };
        elements.push(Element::Rectangle(RectangleElement {
            common: ElementCommon::new(
                node_id.clone(),
                placement.origin,
                placement.size,
                style,
                bound_elements,
            ),
        }));

        let text = &node.payload.text;
        elements.push(Element::Text(TextElement {
            common: ElementCommon::new(
                label_id,
                Point {
                    x: placement.origin.x + (placement.size.width - text.size.width) / 2,
                    y: placement.origin.y + (placement.size.height - text.size.height) / 2,
                },
                text.size,
                ElementStyle::ink(),
                Vec::new(),
            ),
            text: text.lines.join("\n"),
            font_size: FONT_SIZE_PX,
            font_family: FONT_FAMILY_MONOSPACE,
            text_align: "center",
            vertical_align: "middle",
            container_id: node_id,
            original_text: text.label.clone(),
            auto_resize: true,
            line_height: LINE_HEIGHT_RATIO,
        }));
    }

    for ((edge, edge_id), route) in layout_input
        .edges()
        .iter()
        .zip(edge_ids)
        .zip(layout.edge_routes())
    {
        elements.push(Element::Arrow(arrow_element(
            edge_id,
            route,
            &nodes[edge.source].key,
            &nodes[edge.target].key,
        )));
    }
    elements
}

/// Leaves the binding gap between each end and its box, where Excalidraw keeps bound ends.
fn arrow_element(id: String, route: &[Point], source_key: &str, target_key: &str) -> ArrowElement {
    let mut route = route.to_vec();
    if let Some(start) = route.first_mut() {
        start.x += ARROW_GAP_PX;
    }
    if let Some(end) = route.last_mut() {
        end.x = end.x.saturating_sub(ARROW_GAP_PX);
    }
    let origin = route.first().copied().unwrap_or(Point { x: 0, y: 0 });
    let points: Vec<[i64; 2]> = route
        .iter()
        .map(|point| {
            [
                i64::from(point.x) - i64::from(origin.x),
                i64::from(point.y) - i64::from(origin.y),
            ]
        })
        .collect();
    let extent = |axis: usize| {
        let values = points.iter().map(|point| point[axis]);
        let span = values.clone().max().unwrap_or(0) - values.min().unwrap_or(0);
        u32::try_from(span).unwrap_or(u32::MAX)
    };
    let size = Size {
        width: extent(0),
        height: extent(1),
    };
    ArrowElement {
        common: ElementCommon::new(id, origin, size, ElementStyle::ink(), Vec::new()),
        points,
        last_committed_point: None,
        start_binding: Binding::new(source_key),
        end_binding: Binding::new(target_key),
        start_arrowhead: None,
        end_arrowhead: "arrow",
        elbowed: false,
    }
}

fn hex_color(color: RgbColor) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        color.red(),
        color.green(),
        color.blue()
    )
}

/// Mixes [`NODE_FILL_TINT_PERCENT`] of the color onto white.
fn tint(color: RgbColor) -> RgbColor {
    let channel = |value: u8| {
        let mixed = 255 - (255 - u32::from(value)) * NODE_FILL_TINT_PERCENT / 100;
        u8::try_from(mixed).unwrap_or(u8::MAX)
    };
    RgbColor::new(
        channel(color.red()),
        channel(color.green()),
        channel(color.blue()),
    )
}

/// FNV-1a over the text, as the positive 31-bit integer Excalidraw expects.
fn stable_seed(text: &str) -> u32 {
    let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash & 0x7fff_ffff).max(1)
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SceneFile {
    #[serde(rename = "type")]
    kind: &'static str,
    version: u8,
    source: &'static str,
    elements: Vec<Element>,
    app_state: AppState,
    files: EmptyObject,
}

impl SceneFile {
    const fn new(elements: Vec<Element>) -> Self {
        Self {
            kind: "excalidraw",
            version: 2,
            source: "pwf",
            elements,
            app_state: AppState {
                grid_size: None,
                view_background_color: "#ffffff",
            },
            files: EmptyObject {},
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppState {
    grid_size: Option<u32>,
    view_background_color: &'static str,
}

#[derive(Serialize)]
struct EmptyObject {}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Element {
    Rectangle(RectangleElement),
    Text(TextElement),
    Arrow(ArrowElement),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ElementCommon {
    id: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    angle: u8,
    stroke_color: String,
    background_color: String,
    fill_style: &'static str,
    stroke_width: u8,
    stroke_style: StrokeStyle,
    roughness: u8,
    opacity: u8,
    group_ids: [String; 0],
    frame_id: Option<String>,
    roundness: Option<Roundness>,
    seed: u32,
    version: u32,
    version_nonce: u32,
    is_deleted: bool,
    bound_elements: Vec<BoundElement>,
    updated: u64,
    link: Option<String>,
    locked: bool,
}

struct ElementStyle {
    stroke_color: String,
    background_color: String,
    stroke_style: StrokeStyle,
    roundness: Option<Roundness>,
}

impl ElementStyle {
    fn ink() -> Self {
        Self {
            stroke_color: INK_COLOR.to_string(),
            background_color: TRANSPARENT_COLOR.to_string(),
            stroke_style: StrokeStyle::Solid,
            roundness: None,
        }
    }
}

impl ElementCommon {
    fn new(
        id: String,
        origin: Point,
        size: Size,
        style: ElementStyle,
        bound_elements: Vec<BoundElement>,
    ) -> Self {
        let ElementStyle {
            stroke_color,
            background_color,
            stroke_style,
            roundness,
        } = style;
        Self {
            seed: stable_seed(&id),
            version_nonce: stable_seed(&format!("{id}#nonce")),
            id,
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
            angle: 0,
            stroke_color,
            background_color,
            fill_style: "solid",
            stroke_width: 2,
            stroke_style,
            roughness: 0,
            opacity: 100,
            group_ids: [],
            frame_id: None,
            roundness,
            version: 1,
            is_deleted: false,
            bound_elements,
            updated: 1,
            link: None,
            locked: false,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum StrokeStyle {
    Solid,
    Dashed,
}

#[derive(Clone, Copy, Serialize)]
struct Roundness {
    #[serde(rename = "type")]
    kind: u8,
}

#[derive(Serialize)]
struct BoundElement {
    #[serde(rename = "type")]
    kind: &'static str,
    id: String,
}

#[derive(Serialize)]
struct RectangleElement {
    #[serde(flatten)]
    common: ElementCommon,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextElement {
    #[serde(flatten)]
    common: ElementCommon,
    text: String,
    font_size: u32,
    font_family: u8,
    text_align: &'static str,
    vertical_align: &'static str,
    container_id: String,
    original_text: String,
    auto_resize: bool,
    line_height: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArrowElement {
    #[serde(flatten)]
    common: ElementCommon,
    points: Vec<[i64; 2]>,
    last_committed_point: Option<[i64; 2]>,
    start_binding: Binding,
    end_binding: Binding,
    start_arrowhead: Option<&'static str>,
    end_arrowhead: &'static str,
    elbowed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    element_id: String,
    focus: u8,
    gap: u32,
}

impl Binding {
    fn new(node_key: &str) -> Self {
        Self {
            element_id: format!("node:{node_key}"),
            focus: 0,
            gap: ARROW_GAP_PX,
        }
    }
}

#[cfg(test)]
mod tests {
    use pwf_client::task::{TaskDag, TaskDagEdge, TaskDagNode};
    use pwf_models::{
        settings::{RgbColor, TaskStatusColors},
        task::{TaskId, TaskStatus},
    };
    use serde_json::Value;

    use super::{render_scene, wrap_label};
    use crate::{task::dag::output, test_style::color_rgb};

    #[test]
    fn node_and_edge_order_do_not_change_the_scene() {
        let nodes = vec![
            task_node("FOO-0003", TaskStatus::Active),
            task_node("FOO-0001", TaskStatus::Done),
            TaskDagNode::Missing {
                id: task_id("FOO-0002"),
            },
            TaskDagNode::DepthLimit,
            task_node("FOO-0004", TaskStatus::Backlog),
        ];
        let edges = vec![edge(1, 0), edge(2, 0), edge(3, 1), edge(1, 4), edge(4, 0)];
        let reordered_nodes = vec![
            nodes[3].clone(),
            nodes[4].clone(),
            nodes[2].clone(),
            nodes[0].clone(),
            nodes[1].clone(),
        ];
        let reordered_edges = vec![edge(1, 3), edge(4, 1), edge(0, 4), edge(2, 3), edge(4, 3)];

        let scene = render(&task_dag("FOO-0003", nodes, edges));
        let reordered_scene = render(&task_dag("FOO-0003", reordered_nodes, reordered_edges));

        assert_eq!(scene, reordered_scene);
    }

    #[test]
    fn element_ids_and_seeds_come_from_task_ids() {
        let scene = scene_value(&render(&task_dag(
            "FOO-0001",
            vec![task_node("FOO-0001", TaskStatus::Active)],
            Vec::new(),
        )));

        let rectangle = element(&scene, "node:FOO-0001");
        assert_eq!(rectangle["seed"], 1_110_707_761);
        assert_eq!(rectangle["versionNonce"], 1_339_321_353);
        assert_eq!(
            element(&scene, "label:FOO-0001")["containerId"],
            "node:FOO-0001"
        );
    }

    #[test]
    fn every_arrow_binds_to_rectangles_that_list_it() {
        let scene = scene_value(&render(&task_dag(
            "FOO-0003",
            vec![
                task_node("FOO-0003", TaskStatus::Active),
                task_node("FOO-0001", TaskStatus::Done),
                task_node("FOO-0002", TaskStatus::Cancelled),
            ],
            vec![edge(1, 0), edge(2, 0), edge(1, 2)],
        )));

        let arrows: Vec<&Value> = elements(&scene)
            .filter(|element| element["type"] == "arrow")
            .collect();
        assert_eq!(arrows.len(), 3);
        for arrow in arrows {
            for binding in ["startBinding", "endBinding"] {
                let rectangle = element(&scene, arrow[binding]["elementId"].as_str().unwrap());
                assert_eq!(rectangle["type"], "rectangle");
                let bound_ids: Vec<&Value> = rectangle["boundElements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|bound| &bound["id"])
                    .collect();
                assert!(bound_ids.contains(&&arrow["id"]), "{rectangle}");
            }
        }
    }

    #[test]
    fn labels_wrap_at_word_boundaries_within_the_column_limit() {
        assert_eq!(
            wrap_label("FOO-0001 render the dependency graph as a scene"),
            ["FOO-0001 render the", "dependency graph as a scene"]
        );
    }

    #[test]
    fn overlong_words_break_at_the_column_limit() {
        let word = "x".repeat(30);

        assert_eq!(
            wrap_label(&format!("FOO-0001 {word}")),
            ["FOO-0001".to_string(), "x".repeat(28), "xx".to_string(),]
        );
    }

    #[test]
    fn wide_characters_count_as_two_columns() {
        let word = "漢".repeat(15);

        assert_eq!(wrap_label(&word), ["漢".repeat(14), "漢".to_string()]);
    }

    #[test]
    fn placeholder_nodes_are_dashed_and_uncolored() {
        let scene = scene_value(&render(&task_dag(
            "FOO-0001",
            vec![
                task_node("FOO-0001", TaskStatus::Active),
                TaskDagNode::Missing {
                    id: task_id("FOO-0002"),
                },
                TaskDagNode::Unavailable {
                    id: task_id("AUX-0001"),
                },
                TaskDagNode::DepthLimit,
            ],
            vec![edge(1, 0), edge(2, 0), edge(3, 1)],
        )));

        for (rectangle_id, label) in [
            ("node:FOO-0002", "FOO-0002 [missing]"),
            ("node:AUX-0001", "AUX-0001 [unavailable]"),
            ("node:depth-limit:>FOO-0002", "... [depth limit]"),
        ] {
            let rectangle = element(&scene, rectangle_id);
            assert_eq!(rectangle["strokeStyle"], "dashed");
            assert_eq!(rectangle["strokeColor"], "#1e1e1e");
            assert_eq!(rectangle["backgroundColor"], "transparent");
            let label_id = rectangle["boundElements"][0]["id"].as_str().unwrap();
            assert_eq!(element(&scene, label_id)["originalText"], label);
        }
        let root = element(&scene, "node:FOO-0001");
        assert_eq!(root["strokeStyle"], "solid");
        assert_eq!(root["roundness"]["type"], 3);
    }

    #[test]
    fn task_outlines_use_the_terminal_graph_status_colors() {
        let task_status_colors = TaskStatusColors::new(
            Some(RgbColor::new(1, 2, 3)),
            Some(RgbColor::new(4, 5, 6)),
            Some(RgbColor::new(7, 8, 9)),
            Some(RgbColor::new(10, 11, 12)),
        );
        for status in [
            TaskStatus::Active,
            TaskStatus::Backlog,
            TaskStatus::Done,
            TaskStatus::Cancelled,
        ] {
            let graph = task_dag("FOO-0001", vec![task_node("FOO-0001", status)], Vec::new());
            let color = task_status_colors.color_by_status(status);

            let scene = scene_value(&render_scene(&graph, None, task_status_colors).unwrap());
            let terminal = output::render(graph, None, task_status_colors, true);

            let hex = format!(
                "#{:02x}{:02x}{:02x}",
                color.red(),
                color.green(),
                color.blue()
            );
            assert_eq!(
                element(&scene, "node:FOO-0001")["strokeColor"],
                hex.as_str()
            );
            let terminal_color = color_rgb(color.red(), color.green(), color.blue());
            assert!(
                terminal.contains(&format!("{terminal_color}FOO-0001{terminal_color:#}")),
                "{status}: {terminal}"
            );
        }
    }

    fn render(task_dag: &TaskDag) -> String {
        render_scene(task_dag, None, TaskStatusColors::default()).unwrap()
    }

    fn scene_value(scene: &str) -> Value {
        serde_json::from_str(scene).unwrap()
    }

    fn elements(scene: &Value) -> impl Iterator<Item = &Value> {
        scene["elements"].as_array().unwrap().iter()
    }

    fn element<'scene>(scene: &'scene Value, id: &str) -> &'scene Value {
        elements(scene).find(|element| element["id"] == id).unwrap()
    }

    fn task_node(id: &str, status: TaskStatus) -> TaskDagNode {
        TaskDagNode::Task {
            id: task_id(id),
            title: "unused title".to_string(),
            status,
        }
    }

    const fn edge(blocker_node_index: usize, dependent_node_index: usize) -> TaskDagEdge {
        TaskDagEdge {
            blocker_node_index,
            dependent_node_index,
        }
    }

    fn task_dag(root_id: &str, nodes: Vec<TaskDagNode>, edges: Vec<TaskDagEdge>) -> TaskDag {
        TaskDag::try_new(task_id(root_id), nodes, edges).unwrap()
    }

    fn task_id(value: &str) -> TaskId {
        TaskId::try_new(value).unwrap()
    }
}
