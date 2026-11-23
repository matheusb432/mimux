//! Layered left-to-right layout in integer pixels: sources on the left, each edge pointing right.

use std::collections::BTreeSet;

use pwf_client::task::TaskDag;

pub(super) const LAYER_GAP_PX: u32 = 96;
pub(super) const NODE_GAP_PX: u32 = 32;
const DUMMY_HEIGHT_PX: u32 = 24;
const LAYOUT_SWEEP_COUNT: usize = 8;
/// Past this many intermediate points, every edge is drawn straight instead.
const LAYOUT_DUMMY_COUNT_MAX: usize = 4 * TaskDag::NODE_COUNT_MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub(super) width: u32,
    pub(super) height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Point {
    pub(super) x: u32,
    pub(super) y: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placement {
    pub(super) origin: Point,
    pub(super) size: Size,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LayoutNode<Payload> {
    pub(super) key: String,
    pub(super) size: Size,
    pub(super) payload: Payload,
}

/// Connects two node indexes, pointing from `source` to `target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LayoutEdge {
    pub(super) source: usize,
    pub(super) target: usize,
}

/// A graph in canonical order: nodes sorted by unique key, and edges sorted by their endpoints'
/// keys, without duplicates or self-loops. Its layout does not depend on the input order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LayoutInput<Payload> {
    nodes: Vec<LayoutNode<Payload>>,
    edges: Vec<LayoutEdge>,
}

impl<Payload> LayoutInput<Payload> {
    /// Sorts nodes by key and suffixes repeated keys with `#2`, `#3`, and so on in that order.
    /// Edges index `nodes` as given; an edge naming no node is dropped.
    pub(super) fn new(
        nodes: Vec<LayoutNode<Payload>>,
        edges: impl IntoIterator<Item = LayoutEdge>,
    ) -> Self {
        let node_count = nodes.len();
        let mut indexed_nodes: Vec<(usize, LayoutNode<Payload>)> =
            nodes.into_iter().enumerate().collect();
        indexed_nodes.sort_by(|(_, left), (_, right)| left.key.cmp(&right.key));

        let mut canonical_index_by_input_index = vec![0; node_count];
        let mut canonical_nodes = Vec::with_capacity(node_count);
        let mut previous_key: Option<String> = None;
        let mut repeat_count = 1_usize;
        for (canonical_index, (input_index, mut node)) in indexed_nodes.into_iter().enumerate() {
            canonical_index_by_input_index[input_index] = canonical_index;
            if previous_key.as_deref() == Some(node.key.as_str()) {
                repeat_count += 1;
                node.key = format!("{}#{repeat_count}", node.key);
            } else {
                repeat_count = 1;
                previous_key = Some(node.key.clone());
            }
            canonical_nodes.push(node);
        }

        let edges: BTreeSet<LayoutEdge> = edges
            .into_iter()
            .filter(|edge| edge.source < node_count && edge.target < node_count)
            .map(|edge| LayoutEdge {
                source: canonical_index_by_input_index[edge.source],
                target: canonical_index_by_input_index[edge.target],
            })
            .filter(|edge| edge.source != edge.target)
            .collect();
        Self {
            nodes: canonical_nodes,
            edges: edges.into_iter().collect(),
        }
    }

    pub(super) fn nodes(&self) -> &[LayoutNode<Payload>] {
        &self.nodes
    }

    pub(super) fn edges(&self) -> &[LayoutEdge] {
        &self.edges
    }
}

/// Positions indexed like the [`LayoutInput`] they came from.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Layout {
    node_placements: Vec<Placement>,
    node_order: Vec<usize>,
    edge_routes: Vec<Vec<Point>>,
}

impl Layout {
    pub(super) fn node_placements(&self) -> &[Placement] {
        &self.node_placements
    }

    /// Node indexes from the leftmost layer to the rightmost, top to bottom within each.
    pub(super) fn node_order(&self) -> &[usize] {
        &self.node_order
    }

    /// Each edge's points from its source's right side to its target's left side, crossing each
    /// intermediate layer's column level between that layer's boxes.
    pub(super) fn edge_routes(&self) -> &[Vec<Point>] {
        &self.edge_routes
    }
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Node(usize),
    Dummy { edge_index: usize },
}

pub(super) fn layout_graph<Payload>(input: &LayoutInput<Payload>) -> Layout {
    let node_count = input.nodes.len();
    let node_layers = assign_layers(node_count, &input.edges);
    let layer_count = node_layers.iter().max().map_or(0, |layer| layer + 1);

    let mut slots: Vec<Slot> = (0..node_count).map(Slot::Node).collect();
    let mut slot_layers = node_layers.clone();
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let dummy_count: usize = input
        .edges
        .iter()
        .map(|edge| node_layers[edge.target].saturating_sub(node_layers[edge.source] + 1))
        .sum();
    let dummies_on = dummy_count <= LAYOUT_DUMMY_COUNT_MAX;
    for (edge_index, edge) in input.edges.iter().enumerate() {
        let source_layer = node_layers[edge.source];
        let target_layer = node_layers[edge.target];
        if target_layer == source_layer + 1 {
            segments.push((edge.source, edge.target));
        } else if dummies_on && target_layer > source_layer + 1 {
            let mut previous_slot = edge.source;
            for layer in source_layer + 1..target_layer {
                let slot = slots.len();
                slots.push(Slot::Dummy { edge_index });
                slot_layers.push(layer);
                segments.push((previous_slot, slot));
                previous_slot = slot;
            }
            segments.push((previous_slot, edge.target));
        }
    }

    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); layer_count];
    for (slot, layer) in slot_layers.iter().enumerate() {
        layers[*layer].push(slot);
    }
    let layers = order_layers(layers, &slot_layers, &segments, slots.len());

    let slot_sizes: Vec<Size> = slots
        .iter()
        .map(|slot| match slot {
            Slot::Node(node_index) => input.nodes[*node_index].size,
            Slot::Dummy { .. } => Size {
                width: 0,
                height: DUMMY_HEIGHT_PX,
            },
        })
        .collect();
    let (slot_placements, slot_columns) = place_slots(&layers, &slot_sizes);

    let node_placements = slot_placements[..node_count].to_vec();
    let mut dummy_points_by_edge: Vec<Vec<Point>> = vec![Vec::new(); input.edges.len()];
    for ((slot, placement), column) in slots
        .iter()
        .zip(&slot_placements)
        .zip(&slot_columns)
        .skip(node_count)
    {
        if let Slot::Dummy { edge_index } = slot {
            let y = placement.origin.y + placement.size.height / 2;
            dummy_points_by_edge[*edge_index].extend([
                Point { x: column.x, y },
                Point {
                    x: column.x + column.width,
                    y,
                },
            ]);
        }
    }
    let edge_routes = input
        .edges
        .iter()
        .zip(dummy_points_by_edge)
        .map(|(edge, dummy_points)| {
            let source = node_placements[edge.source];
            let target = node_placements[edge.target];
            let mut route = Vec::with_capacity(dummy_points.len() + 2);
            route.push(Point {
                x: source.origin.x + source.size.width,
                y: source.origin.y + source.size.height / 2,
            });
            route.extend(dummy_points);
            route.push(Point {
                x: target.origin.x,
                y: target.origin.y + target.size.height / 2,
            });
            route
        })
        .collect();
    let node_order = layers
        .iter()
        .flatten()
        .filter_map(|slot| match slots[*slot] {
            Slot::Node(node_index) => Some(node_index),
            Slot::Dummy { .. } => None,
        })
        .collect();

    Layout {
        node_placements,
        node_order,
        edge_routes,
    }
}

/// Longest path from the sources, visiting ready nodes in index order. A node on a cycle keeps
/// the layer its acyclic predecessors gave it.
fn assign_layers(node_count: usize, edges: &[LayoutEdge]) -> Vec<usize> {
    let mut targets_by_source: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut source_counts = vec![0_usize; node_count];
    for edge in edges {
        targets_by_source[edge.source].push(edge.target);
        source_counts[edge.target] += 1;
    }
    let mut node_layers = vec![0_usize; node_count];
    let mut ready: BTreeSet<usize> = (0..node_count)
        .filter(|node_index| source_counts[*node_index] == 0)
        .collect();
    while let Some(node_index) = ready.pop_first() {
        for target in &targets_by_source[node_index] {
            node_layers[*target] = node_layers[*target].max(node_layers[node_index] + 1);
            source_counts[*target] -= 1;
            if source_counts[*target] == 0 {
                ready.insert(*target);
            }
        }
    }
    node_layers
}

/// Barycenter sweeps, alternating direction, keeping the first ordering with the fewest
/// crossings between adjacent layers.
fn order_layers(
    mut layers: Vec<Vec<usize>>,
    slot_layers: &[usize],
    segments: &[(usize, usize)],
    slot_count: usize,
) -> Vec<Vec<usize>> {
    let mut upper_neighbors: Vec<Vec<usize>> = vec![Vec::new(); slot_count];
    let mut lower_neighbors: Vec<Vec<usize>> = vec![Vec::new(); slot_count];
    for (upper, lower) in segments {
        upper_neighbors[*lower].push(*upper);
        lower_neighbors[*upper].push(*lower);
    }
    let mut slot_ranks = vec![0_usize; slot_count];
    for layer in &layers {
        update_ranks(layer, &mut slot_ranks);
    }

    let mut best_layers = layers.clone();
    let mut best_crossing_count = count_crossings(segments, slot_layers, &slot_ranks);
    for sweep_index in 0..LAYOUT_SWEEP_COUNT {
        let layer_count = layers.len();
        let left_to_right = sweep_index % 2 == 0;
        let layer_indexes: Vec<usize> = if left_to_right {
            (1..layer_count).collect()
        } else {
            (0..layer_count.saturating_sub(1)).rev().collect()
        };
        let fixed_neighbors = if left_to_right {
            &upper_neighbors
        } else {
            &lower_neighbors
        };
        for layer_index in layer_indexes {
            let layer = &mut layers[layer_index];
            sort_by_barycenter(layer, fixed_neighbors, &slot_ranks);
            update_ranks(layer, &mut slot_ranks);
        }
        let crossing_count = count_crossings(segments, slot_layers, &slot_ranks);
        if crossing_count < best_crossing_count {
            best_crossing_count = crossing_count;
            best_layers.clone_from(&layers);
        }
    }
    best_layers
}

fn update_ranks(layer: &[usize], slot_ranks: &mut [usize]) {
    for (rank, slot) in layer.iter().enumerate() {
        slot_ranks[*slot] = rank;
    }
}

/// Compares barycenters as exact fractions; a slot without fixed neighbors stays at its rank.
fn sort_by_barycenter(layer: &mut [usize], fixed_neighbors: &[Vec<usize>], slot_ranks: &[usize]) {
    let barycenter = |slot: usize| -> (u64, u64) {
        let neighbors = &fixed_neighbors[slot];
        if neighbors.is_empty() {
            return (to_u64(slot_ranks[slot]), 1);
        }
        let rank_sum = neighbors
            .iter()
            .map(|neighbor| to_u64(slot_ranks[*neighbor]))
            .sum();
        (rank_sum, to_u64(neighbors.len()))
    };
    layer.sort_by(|left, right| {
        let (left_sum, left_count) = barycenter(*left);
        let (right_sum, right_count) = barycenter(*right);
        (left_sum * right_count).cmp(&(right_sum * left_count))
    });
}

fn count_crossings(
    segments: &[(usize, usize)],
    slot_layers: &[usize],
    slot_ranks: &[usize],
) -> u64 {
    let mut crossing_count = 0_u64;
    for (index, (first_upper, first_lower)) in segments.iter().enumerate() {
        for (second_upper, second_lower) in &segments[index + 1..] {
            if slot_layers[*first_upper] != slot_layers[*second_upper] {
                continue;
            }
            let upper_order = slot_ranks[*first_upper].cmp(&slot_ranks[*second_upper]);
            let lower_order = slot_ranks[*first_lower].cmp(&slot_ranks[*second_lower]);
            if upper_order.is_ne() && lower_order.is_ne() && upper_order != lower_order {
                crossing_count += 1;
            }
        }
    }
    crossing_count
}

#[derive(Clone, Copy, Debug)]
struct Column {
    x: u32,
    width: u32,
}

/// Centers each slot in its layer's column, and each layer's stack against the tallest one.
fn place_slots(layers: &[Vec<usize>], slot_sizes: &[Size]) -> (Vec<Placement>, Vec<Column>) {
    let mut slot_columns = vec![Column { x: 0, width: 0 }; slot_sizes.len()];
    let mut slot_placements = vec![
        Placement {
            origin: Point { x: 0, y: 0 },
            size: Size {
                width: 0,
                height: 0,
            },
        };
        slot_sizes.len()
    ];
    let layer_widths: Vec<u32> = layers
        .iter()
        .map(|layer| {
            layer
                .iter()
                .map(|slot| slot_sizes[*slot].width)
                .max()
                .unwrap_or(0)
        })
        .collect();
    let layer_heights: Vec<u32> = layers
        .iter()
        .map(|layer| {
            let slot_height_sum: u32 = layer.iter().map(|slot| slot_sizes[*slot].height).sum();
            let gap_count = u32::try_from(layer.len().saturating_sub(1)).unwrap_or(u32::MAX);
            slot_height_sum + NODE_GAP_PX * gap_count
        })
        .collect();
    let layer_height_max = layer_heights.iter().copied().max().unwrap_or(0);

    let mut layer_x = 0;
    for ((layer, layer_width), layer_height) in layers.iter().zip(&layer_widths).zip(&layer_heights)
    {
        let mut slot_y = (layer_height_max - layer_height) / 2;
        for slot in layer {
            let size = slot_sizes[*slot];
            slot_placements[*slot] = Placement {
                origin: Point {
                    x: layer_x + (layer_width - size.width) / 2,
                    y: slot_y,
                },
                size,
            };
            slot_columns[*slot] = Column {
                x: layer_x,
                width: *layer_width,
            };
            slot_y += size.height + NODE_GAP_PX;
        }
        layer_x += layer_width + LAYER_GAP_PX;
    }
    (slot_placements, slot_columns)
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{LayoutEdge, LayoutInput, LayoutNode, Point, Size, layout_graph};

    #[test]
    fn every_blocker_column_is_left_of_its_dependent() {
        let input = layout_input(
            &[
                ("a", 120, 50),
                ("b", 300, 75),
                ("c", 120, 50),
                ("d", 200, 50),
            ],
            &[(0, 1), (0, 2), (1, 3), (2, 3), (0, 3)],
        );

        let layout = layout_graph(&input);

        for edge in input.edges() {
            let source = layout.node_placements()[edge.source];
            let target = layout.node_placements()[edge.target];
            assert!(
                source.origin.x + source.size.width < target.origin.x,
                "{edge:?} in {layout:?}"
            );
        }
    }

    #[test]
    fn boxes_in_one_layer_do_not_overlap() {
        let input = layout_input(
            &[
                ("a", 120, 50),
                ("b", 120, 75),
                ("c", 160, 100),
                ("d", 120, 50),
            ],
            &[(0, 1), (0, 2), (0, 3)],
        );

        let layout = layout_graph(&input);

        let mut layer: Vec<_> = layout.node_placements()[1..].to_vec();
        layer.sort_by_key(|placement| placement.origin.y);
        for pair in layer.windows(2) {
            assert!(
                pair[0].origin.y + pair[0].size.height < pair[1].origin.y,
                "{pair:?}"
            );
        }
    }

    #[test]
    fn lone_node_sits_at_the_origin() {
        let input = layout_input(&[("root", 120, 50)], &[]);

        let layout = layout_graph(&input);

        assert_eq!(layout.node_placements()[0].origin, Point { x: 0, y: 0 });
        assert_eq!(layout.node_order(), &[0]);
    }

    #[test]
    fn input_order_does_not_change_the_layout() {
        let ordered = layout_input(
            &[
                ("a", 120, 50),
                ("b", 140, 50),
                ("c", 160, 75),
                ("d", 120, 50),
            ],
            &[(0, 1), (0, 2), (1, 3), (2, 3), (0, 3)],
        );
        let permuted = layout_input(
            &[
                ("d", 120, 50),
                ("c", 160, 75),
                ("a", 120, 50),
                ("b", 140, 50),
            ],
            &[(2, 0), (1, 0), (3, 0), (2, 1), (2, 3), (2, 1)],
        );

        assert_eq!(ordered, permuted);
        assert_eq!(layout_graph(&ordered), layout_graph(&permuted));
    }

    #[test]
    fn repeated_keys_get_numbered_suffixes() {
        let input = layout_input(&[("x", 120, 50), ("w", 120, 50), ("x", 120, 50)], &[]);

        let keys: Vec<&str> = input.nodes().iter().map(|node| node.key.as_str()).collect();

        assert_eq!(keys, ["w", "x", "x#2"]);
    }

    #[test]
    fn long_edge_crosses_each_intermediate_column_between_its_boxes() {
        let input = layout_input(
            &[
                ("a", 120, 50),
                ("b", 120, 50),
                ("c", 120, 50),
                ("d", 120, 50),
            ],
            &[(0, 1), (1, 2), (2, 3), (0, 3)],
        );

        let layout = layout_graph(&input);

        let long_edge_index = input
            .edges()
            .iter()
            .position(|edge| {
                *edge
                    == LayoutEdge {
                        source: 0,
                        target: 3,
                    }
            })
            .unwrap();
        let route = &layout.edge_routes()[long_edge_index];
        assert_eq!(route.len(), 6, "{route:?}");
        let source = layout.node_placements()[0];
        let target = layout.node_placements()[3];
        assert_eq!(route[0].x, source.origin.x + source.size.width);
        assert_eq!(route[5].x, target.origin.x);
        for (column_index, node_index) in [(1, 1), (2, 2)] {
            let entry = route[2 * column_index - 1];
            let exit = route[2 * column_index];
            let node = layout.node_placements()[node_index];
            assert_eq!(entry.y, exit.y);
            assert!(entry.x <= node.origin.x && node.origin.x + node.size.width <= exit.x);
            assert!(
                exit.y < node.origin.y || node.origin.y + node.size.height < exit.y,
                "{route:?} crosses {node:?}"
            );
        }
    }

    #[test]
    fn edges_are_straight_past_the_intermediate_point_limit() {
        let node_count = 100;
        let keys: Vec<String> = (0..node_count)
            .map(|index| format!("n{index:03}"))
            .collect();
        let nodes: Vec<(&str, u32, u32)> = keys.iter().map(|key| (key.as_str(), 120, 50)).collect();
        let mut edges: Vec<(usize, usize)> =
            (1..node_count).map(|index| (index - 1, index)).collect();
        edges.extend((2..node_count).map(|index| (0, index)));
        let input = layout_input(&nodes, &edges);

        let layout = layout_graph(&input);

        assert!(layout.edge_routes().iter().all(|route| route.len() == 2));
    }

    fn layout_input(nodes: &[(&str, u32, u32)], edges: &[(usize, usize)]) -> LayoutInput<()> {
        LayoutInput::new(
            nodes
                .iter()
                .map(|(key, width, height)| LayoutNode {
                    key: (*key).to_string(),
                    size: Size {
                        width: *width,
                        height: *height,
                    },
                    payload: (),
                })
                .collect(),
            edges.iter().map(|(source, target)| LayoutEdge {
                source: *source,
                target: *target,
            }),
        )
    }
}
