use opengrip_core::{SchemaInfo, TableInfo};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ErNode {
    pub table: TableInfo,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErEdge {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

#[derive(Debug, Clone)]
pub struct ErDiagram {
    pub nodes: Vec<ErNode>,
    pub edges: Vec<ErEdge>,
}

impl ErDiagram {
    pub fn from_schemas(schemas: &[SchemaInfo]) -> Self {
        let mut tables: Vec<TableInfo> = schemas
            .iter()
            .flat_map(|s| s.tables.iter().cloned())
            .collect();

        // Put root tables (referenced by others, fewer outgoing FKs) first for cleaner layout
        tables.sort_by(|a, b| {
            a.foreign_keys
                .len()
                .cmp(&b.foreign_keys.len())
                .then_with(|| a.name.cmp(&b.name))
        });

        let cols_per_row = 3usize;
        let card_w = 240.0_f32;
        let gap_x = 56.0_f32;
        let gap_y = 44.0_f32;
        let margin = 28.0_f32;

        let mut row_heights = vec![0.0_f32; tables.len().div_ceil(cols_per_row)];
        let card_heights: Vec<f32> = tables
            .iter()
            .map(|t| 42.0 + (t.columns.len().clamp(1, 14) as f32) * 20.0 + 12.0)
            .collect();

        for (idx, &h) in card_heights.iter().enumerate() {
            let r = idx / cols_per_row;
            row_heights[r] = row_heights[r].max(h);
        }

        let mut row_y = Vec::with_capacity(row_heights.len());
        let mut cur_y = margin;
        for h in &row_heights {
            row_y.push(cur_y);
            cur_y += *h + gap_y;
        }

        let mut nodes = Vec::with_capacity(tables.len());
        let mut edges = Vec::new();

        for (idx, table) in tables.into_iter().enumerate() {
            let r = idx / cols_per_row;
            let c = idx % cols_per_row;
            let x = margin + (c as f32) * (card_w + gap_x);
            let y = row_y[r];
            let height = card_heights[idx];

            for fk in &table.foreign_keys {
                let target_q = if fk.target_schema.is_empty() || fk.target_schema == "main" {
                    fk.target_table.clone()
                } else {
                    format!("{}.{}", fk.target_schema, fk.target_table)
                };
                edges.push(ErEdge {
                    from_table: table.qualified_name(),
                    from_column: fk.column.clone(),
                    to_table: target_q,
                    to_column: fk.target_column.clone(),
                });
            }

            nodes.push(ErNode {
                table,
                x,
                y,
                width: card_w,
                height,
            });
        }

        Self { nodes, edges }
    }

    /// Return a subgraph containing `table_name` and all tables reachable within `hops` FK edges
    /// (treating FK relationships as undirected so both parents and children are included).
    pub fn focus_neighbors(&self, table_name: &str, hops: usize) -> Self {
        use std::collections::{HashSet, VecDeque};
        let Some(seed) = self.nodes.iter().find(|n| {
            n.table.qualified_name().eq_ignore_ascii_case(table_name)
                || n.table.name.eq_ignore_ascii_case(table_name)
        }) else {
            return Self {
                nodes: Vec::new(),
                edges: Vec::new(),
            };
        };
        // Map both qualified and unqualified lowercase names to canonical qualified keys.
        let mut key_lookup: HashMap<String, String> = HashMap::new();
        for n in &self.nodes {
            let canon = n.table.qualified_name().to_ascii_lowercase();
            key_lookup
                .entry(canon.clone())
                .or_insert_with(|| canon.clone());
            key_lookup
                .entry(n.table.name.to_ascii_lowercase())
                .or_insert(canon);
        }
        let resolve = |raw: &str| -> String {
            let lower = raw.to_ascii_lowercase();
            if let Some(k) = key_lookup.get(&lower) {
                return k.clone();
            }
            let tail = raw.rsplit('.').next().unwrap_or(raw).to_ascii_lowercase();
            key_lookup.get(&tail).cloned().unwrap_or(lower)
        };

        let seed_key = seed.table.qualified_name().to_ascii_lowercase();
        let mut visited = HashSet::from([seed_key.clone()]);
        let mut queue = VecDeque::from([(seed_key, 0usize)]);
        while let Some((cur, dist)) = queue.pop_front() {
            if dist >= hops {
                continue;
            }
            for e in &self.edges {
                let from_k = resolve(&e.from_table);
                let to_k = resolve(&e.to_table);
                if from_k == cur && visited.insert(to_k.clone()) {
                    queue.push_back((to_k, dist + 1));
                } else if to_k == cur && visited.insert(from_k.clone()) {
                    queue.push_back((from_k, dist + 1));
                }
            }
        }
        let mut nodes: Vec<ErNode> = self
            .nodes
            .iter()
            .filter(|n| visited.contains(&n.table.qualified_name().to_ascii_lowercase()))
            .cloned()
            .collect();
        // Repack surviving nodes into a compact grid so `to_svg()` has no sparse margins.
        let cols = 3usize;
        let gap_x = 56.0_f32;
        let gap_y = 44.0_f32;
        let mut col_x = 24.0_f32;
        let mut row_y = 24.0_f32;
        let mut row_max_h = 0.0_f32;
        for (idx, n) in nodes.iter_mut().enumerate() {
            if idx > 0 && idx % cols == 0 {
                col_x = 24.0;
                row_y += row_max_h + gap_y;
                row_max_h = 0.0;
            }
            n.x = col_x;
            n.y = row_y;
            col_x += n.width + gap_x;
            row_max_h = row_max_h.max(n.height);
        }
        let edges: Vec<ErEdge> = self
            .edges
            .iter()
            .filter(|e| {
                visited.contains(&resolve(&e.from_table)) && visited.contains(&resolve(&e.to_table))
            })
            .cloned()
            .collect();
        Self { nodes, edges }
    }

    /// Export the ER diagram as a Mermaid `erDiagram` block.
    pub fn to_mermaid(&self) -> String {
        let mut out = String::from("erDiagram\n");
        for node in &self.nodes {
            let name = sanitize_mermaid_ident(&node.table.name);
            out.push_str(&format!("    {name} {{\n"));
            for col in &node.table.columns {
                let ty = sanitize_mermaid_type(&col.data_type);
                let col_name = sanitize_mermaid_ident(&col.name);
                let key_tag = if col.is_primary_key {
                    " PK"
                } else if node.table.foreign_key_for_column(&col.name).is_some() {
                    " FK"
                } else {
                    ""
                };
                out.push_str(&format!("        {ty} {col_name}{key_tag}\n"));
            }
            out.push_str("    }\n");
        }

        if !self.edges.is_empty() {
            out.push('\n');
            for edge in &self.edges {
                let from = sanitize_mermaid_ident(
                    edge.from_table
                        .rsplit('.')
                        .next()
                        .unwrap_or(&edge.from_table),
                );
                let to = sanitize_mermaid_ident(
                    edge.to_table.rsplit('.').next().unwrap_or(&edge.to_table),
                );
                out.push_str(&format!(
                    "    {to} ||--o{{ {from} : \"{} -> {}\"\n",
                    edge.from_column, edge.to_column
                ));
            }
        }
        out
    }

    /// Render a standalone vector SVG ER diagram with table cards and Bezier FK arrows.
    pub fn to_svg(&self) -> String {
        let total_w = self
            .nodes
            .iter()
            .map(|n| n.x + n.width + 40.0)
            .fold(640.0_f32, f32::max);
        let total_h = self
            .nodes
            .iter()
            .map(|n| n.y + n.height + 40.0)
            .fold(400.0_f32, f32::max);

        let node_lookup: HashMap<String, &ErNode> = self
            .nodes
            .iter()
            .flat_map(|n| {
                vec![
                    (n.table.qualified_name().to_lowercase(), n),
                    (n.table.name.to_lowercase(), n),
                ]
            })
            .collect();

        let mut svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{total_w:.0}" height="{total_h:.0}" viewBox="0 0 {total_w:.0} {total_h:.0}" font-family="-apple-system, BlinkMacSystemFont, 'SF Mono', monospace">
  <defs>
    <marker id="arrow" markerWidth="10" markerHeight="7" refX="9" refY="3.5" orient="auto">
      <polygon points="0 0, 10 3.5, 0 7" fill="#60a5fa" />
    </marker>
  </defs>
  <rect width="100%" height="100%" fill="#111318" />
"##
        );

        // Draw FK relationship curves underneath cards
        for edge in &self.edges {
            let Some(from_n) = node_lookup
                .get(&edge.from_table.to_lowercase())
                .or_else(|| {
                    node_lookup.get(
                        &edge
                            .from_table
                            .rsplit('.')
                            .next()
                            .unwrap_or("")
                            .to_lowercase(),
                    )
                })
            else {
                continue;
            };
            let Some(to_n) = node_lookup.get(&edge.to_table.to_lowercase()).or_else(|| {
                node_lookup.get(
                    &edge
                        .to_table
                        .rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_lowercase(),
                )
            }) else {
                continue;
            };

            let x1 = from_n.x + from_n.width / 2.0;
            let y1 = from_n.y + 18.0;
            let x2 = to_n.x + to_n.width / 2.0;
            let y2 = to_n.y + to_n.height / 2.0;
            let cx = (x1 + x2) / 2.0;
            svg.push_str(&format!(
                r##"  <path d="M {x1:.1} {y1:.1} C {cx:.1} {y1:.1}, {cx:.1} {y2:.1}, {x2:.1} {y2:.1}" fill="none" stroke="#60a5fa" stroke-width="1.6" stroke-opacity="0.7" marker-end="url(#arrow)" />
"##
            ));
        }

        // Draw table cards
        for node in &self.nodes {
            let x = node.x;
            let y = node.y;
            let w = node.width;
            let h = node.height;
            let title = xml_escape(&node.table.qualified_name());
            svg.push_str(&format!(
                r##"  <g>
    <rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="8" fill="#1b1f2a" stroke="#334155" stroke-width="1.2" />
    <rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="32" rx="8" fill="#262c3d" />
    <text x="{:.1}" y="{:.1}" fill="#f8fafc" font-size="12" font-weight="700">{title}</text>
"##,
                x + 12.0,
                y + 20.0
            ));

            for (i, col) in node.table.columns.iter().take(14).enumerate() {
                let cy = y + 50.0 + (i as f32) * 20.0;
                let badge = if col.is_primary_key {
                    "PK "
                } else if node.table.foreign_key_for_column(&col.name).is_some() {
                    "FK "
                } else {
                    "   "
                };
                let cname = xml_escape(&col.name);
                let ctype = xml_escape(&col.data_type.to_lowercase());
                let badge_color = if col.is_primary_key {
                    "#f59e0b"
                } else if node.table.foreign_key_for_column(&col.name).is_some() {
                    "#60a5fa"
                } else {
                    "#94a3b8"
                };
                svg.push_str(&format!(
                    r##"    <text x="{:.1}" y="{cy:.1}" fill="{badge_color}" font-size="10" font-weight="700">{badge}</text>
    <text x="{:.1}" y="{cy:.1}" fill="#e2e8f0" font-size="11">{cname}</text>
    <text x="{:.1}" y="{cy:.1}" fill="#94a3b8" font-size="10" text-anchor="end">{ctype}</text>
"##,
                    x + 10.0,
                    x + 32.0,
                    x + w - 10.0
                ));
            }
            svg.push_str("  </g>\n");
        }

        svg.push_str("</svg>\n");
        svg
    }
}

fn sanitize_mermaid_ident(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn sanitize_mermaid_type(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "any".to_string()
    } else {
        clean.to_lowercase()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Positioned table node produced by layered (Sugiyama-style) ER auto-layout.
#[derive(Debug, Clone)]
pub struct ErLayoutNode {
    pub table_id: String,
    pub layer: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Orthogonal Manhattan polyline route connecting a foreign-key column to its parent table.
#[derive(Debug, Clone)]
pub struct ErOrthogonalEdge {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub points: Vec<(f32, f32)>,
}

/// Complete layered graph layout for interactive ER rendering & routed SVG export.
#[derive(Debug, Clone)]
pub struct ErLayeredLayout {
    pub nodes: Vec<ErLayoutNode>,
    pub edges: Vec<ErOrthogonalEdge>,
    pub canvas_width: f32,
    pub canvas_height: f32,
}

impl ErDiagram {
    /// Compute a Sugiyama-style topological layered layout with orthogonal Manhattan FK routing.
    /// Pre-computes node IDs once and indexes by `&str` so 1,000+ table schemas lay out rapidly.
    pub fn compute_layered_layout(&self) -> ErLayeredLayout {
        let node_ids: Vec<String> = self
            .nodes
            .iter()
            .map(|n| n.table.qualified_name())
            .collect();

        // Normalized case-insensitive lookup map supporting both `schema.table` and bare `table`.
        let mut id_lookup: HashMap<String, &str> = HashMap::with_capacity(node_ids.len() * 2);
        let mut col_lookup: HashMap<&str, &[opengrip_core::ColumnInfo]> =
            HashMap::with_capacity(node_ids.len());
        for (idx, nid) in node_ids.iter().enumerate() {
            id_lookup.insert(nid.to_ascii_lowercase(), nid.as_str());
            let bare = self.nodes[idx].table.name.to_ascii_lowercase();
            id_lookup.entry(bare).or_insert(nid.as_str());
            col_lookup.insert(nid.as_str(), self.nodes[idx].table.columns.as_slice());
        }
        let resolve_node_id = |raw: &str| -> Option<&str> {
            id_lookup
                .get(&raw.to_ascii_lowercase())
                .copied()
                .or_else(|| {
                    raw.rsplit('.')
                        .next()
                        .and_then(|bare| id_lookup.get(&bare.to_ascii_lowercase()).copied())
                })
        };

        let mut in_degree: HashMap<&str, usize> = HashMap::with_capacity(node_ids.len());
        for nid in &node_ids {
            in_degree.insert(nid.as_str(), 0);
        }
        for edge in &self.edges {
            if let (Some(from_id), Some(to_id)) = (
                resolve_node_id(&edge.from_table),
                resolve_node_id(&edge.to_table),
            ) && from_id != to_id
                && let Some(deg) = in_degree.get_mut(from_id)
            {
                *deg += 1;
            }
        }

        // Assign layers: root parent tables (in-degree 0) on left, referencing child tables to the right
        let mut layers: HashMap<&str, usize> = HashMap::with_capacity(node_ids.len());
        for nid in &node_ids {
            let depth = if *in_degree.get(nid.as_str()).unwrap_or(&0) == 0 {
                0
            } else {
                1
            };
            layers.insert(nid.as_str(), depth);
        }
        // Relax edges up to 4 passes for deeper FK chains
        for _ in 0..4 {
            let mut changed = false;
            for edge in &self.edges {
                let (Some(from_id), Some(to_id)) = (
                    resolve_node_id(&edge.from_table),
                    resolve_node_id(&edge.to_table),
                ) else {
                    continue;
                };
                if from_id == to_id {
                    continue;
                }
                let parent_layer = *layers.get(to_id).unwrap_or(&0);
                if let Some(child_layer) = layers.get_mut(from_id) {
                    let target = (parent_layer + 1).min(5);
                    if *child_layer < target {
                        *child_layer = target;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }

        let mut by_layer: std::collections::BTreeMap<usize, Vec<usize>> =
            std::collections::BTreeMap::new();
        for (idx, nid) in node_ids.iter().enumerate() {
            let l = *layers.get(nid.as_str()).unwrap_or(&0);
            by_layer.entry(l).or_default().push(idx);
        }

        let col_w = 240.0f32;
        let col_gap = 90.0f32;
        let row_gap = 36.0f32;
        let pad = 32.0f32;

        let mut layout_nodes = Vec::with_capacity(self.nodes.len());
        let mut pos_map: HashMap<&str, (f32, f32, f32, f32)> =
            HashMap::with_capacity(self.nodes.len());
        let mut max_x = 600.0f32;
        let mut max_y = 400.0f32;

        for (layer_idx, group) in &by_layer {
            let x = pad + (*layer_idx as f32) * (col_w + col_gap);
            let mut y = pad;
            for &node_idx in group {
                let node = &self.nodes[node_idx];
                let h = 44.0 + (node.table.columns.len().min(12) as f32) * 20.0;
                let nid = node_ids[node_idx].as_str();
                layout_nodes.push(ErLayoutNode {
                    table_id: node_ids[node_idx].clone(),
                    layer: *layer_idx,
                    x,
                    y,
                    width: col_w,
                    height: h,
                });
                pos_map.insert(nid, (x, y, col_w, h));
                max_x = max_x.max(x + col_w + pad);
                max_y = max_y.max(y + h + pad);
                y += h + row_gap;
            }
        }

        let anchor_y_for_col = |nid: &str, col_name: &str, top_y: f32, h: f32| -> f32 {
            if let Some(cols) = col_lookup.get(nid)
                && let Some(pos) = cols
                    .iter()
                    .take(12)
                    .position(|c| c.name.eq_ignore_ascii_case(col_name))
            {
                return (top_y + 42.0 + (pos as f32) * 20.0).min(top_y + h - 8.0);
            }
            top_y + h * 0.5
        };

        // Route orthogonal Manhattan polylines between exact column anchor rows
        let mut routed_edges = Vec::with_capacity(self.edges.len());
        for (idx, edge) in self.edges.iter().enumerate() {
            let (Some(from_id), Some(to_id)) = (
                resolve_node_id(&edge.from_table),
                resolve_node_id(&edge.to_table),
            ) else {
                continue;
            };
            let Some(&(fx, fy, fw, fh)) = pos_map.get(from_id) else {
                continue;
            };
            let Some(&(tx, ty, tw, th)) = pos_map.get(to_id) else {
                continue;
            };
            let start_y = anchor_y_for_col(from_id, &edge.from_column, fy, fh);
            let end_y = anchor_y_for_col(to_id, &edge.to_column, ty, th);
            let lane_offset = ((idx % 5) as f32 - 2.0) * 10.0;
            let points = if fx >= tx + tw {
                let mid_x = (tx + tw + fx) * 0.5 + lane_offset;
                vec![
                    (fx, start_y),
                    (mid_x, start_y),
                    (mid_x, end_y),
                    (tx + tw, end_y),
                ]
            } else {
                let mid_x = (fx + fw + tx) * 0.5 + lane_offset;
                vec![
                    (fx + fw, start_y),
                    (mid_x, start_y),
                    (mid_x, end_y),
                    (tx, end_y),
                ]
            };
            routed_edges.push(ErOrthogonalEdge {
                from_table: from_id.to_string(),
                from_column: edge.from_column.clone(),
                to_table: to_id.to_string(),
                to_column: edge.to_column.clone(),
                points,
            });
        }

        ErLayeredLayout {
            nodes: layout_nodes,
            edges: routed_edges,
            canvas_width: max_x,
            canvas_height: max_y,
        }
    }

    /// Export a layered ER diagram SVG with orthogonal routed FK connector lines and arrowheads.
    pub fn to_routed_svg(&self) -> String {
        let layout = self.compute_layered_layout();
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.0}\" height=\"{:.0}\" viewBox=\"0 0 {:.0} {:.0}\">\n\
             <defs><marker id=\"arrow\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"6\" markerHeight=\"6\" orient=\"auto-start-reverse\">\
             <path d=\"M 0 1 L 10 5 L 0 9 z\" fill=\"#3574F0\"/></marker></defs>\n\
             <rect width=\"100%\" height=\"100%\" fill=\"#1E1F22\"/>\n",
            layout.canvas_width, layout.canvas_height, layout.canvas_width, layout.canvas_height
        );
        for edge in &layout.edges {
            let pts = edge
                .points
                .iter()
                .map(|(x, y)| format!("{x:.1},{y:.1}"))
                .collect::<Vec<_>>()
                .join(" ");
            out.push_str(&format!(
                "  <polyline points=\"{pts}\" fill=\"none\" stroke=\"#3574F0\" stroke-width=\"1.6\" marker-end=\"url(#arrow)\"/>\n"
            ));
        }
        for ln in &layout.nodes {
            out.push_str(&format!(
                "  <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"6\" fill=\"#2B2D30\" stroke=\"#43454A\"/>\n\
                   <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#DFE1E5\" font-family=\"monospace\" font-size=\"12\" font-weight=\"bold\">{}</text>\n",
                ln.x,
                ln.y,
                ln.width,
                ln.height,
                ln.x + 10.0,
                ln.y + 22.0,
                xml_escape(&ln.table_id)
            ));
        }
        out.push_str("</svg>\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{ColumnInfo, ForeignKeyInfo, TableKind};

    #[test]
    fn builds_mermaid_and_svg_from_schema_fks() {
        let schemas = vec![SchemaInfo {
            name: "main".to_string(),
            tables: vec![
                TableInfo {
                    schema: "main".to_string(),
                    name: "organizations".to_string(),
                    kind: TableKind::Table,
                    columns: vec![ColumnInfo {
                        name: "id".to_string(),
                        data_type: "INTEGER".to_string(),
                        nullable: false,
                        is_primary_key: true,
                        default_value: None,
                        comment: None,
                        enum_values: Vec::new(),
                    }],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(3),
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "main".to_string(),
                    name: "projects".to_string(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "org_id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: vec![ForeignKeyInfo {
                        column: "org_id".to_string(),
                        target_schema: "main".to_string(),
                        target_table: "organizations".to_string(),
                        target_column: "id".to_string(),
                    }],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(6),
                    comment: None,
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let diagram = ErDiagram::from_schemas(&schemas);
        assert_eq!(diagram.nodes.len(), 2);
        assert_eq!(diagram.edges.len(), 1);
        let mermaid = diagram.to_mermaid();
        assert!(mermaid.contains("organizations ||--o{ projects"));
        let svg = diagram.to_svg();
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("organizations"));

        let layout = diagram.compute_layered_layout();
        assert_eq!(layout.nodes.len(), 2);
        assert_eq!(layout.edges.len(), 1);
        assert_eq!(layout.edges[0].points.len(), 4);
        let routed_svg = diagram.to_routed_svg();
        assert!(routed_svg.contains("<polyline"));
    }

    fn mk_table(schema: &str, name: &str, col_count: usize, fks: Vec<ForeignKeyInfo>) -> TableInfo {
        let columns = (0..col_count)
            .map(|i| ColumnInfo {
                name: if i == 0 {
                    "id".to_string()
                } else {
                    format!("col_{i}")
                },
                data_type: if i == 1 {
                    "".to_string()
                } else {
                    "VARCHAR(255)".to_string()
                },
                nullable: i > 0,
                is_primary_key: i == 0,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            })
            .collect();
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            kind: TableKind::Table,
            columns,
            foreign_keys: fks,
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        }
    }

    #[test]
    fn handles_empty_schemas_and_clamping_and_multirow_grid_sorting() {
        // Empty schemas
        let empty = ErDiagram::from_schemas(&[]);
        assert!(empty.nodes.is_empty());
        assert!(empty.edges.is_empty());
        assert_eq!(empty.to_mermaid(), "erDiagram\n");
        assert!(empty.to_svg().contains("width=\"640\""));
        let empty_layout = empty.compute_layered_layout();
        assert_eq!(empty_layout.canvas_width, 600.0);
        assert_eq!(empty_layout.canvas_height, 400.0);

        // >3 tables for multi-row grid, 0-col and >14-col clamping, FK-count sorting
        let schemas = vec![SchemaInfo {
            name: "main".into(),
            tables: vec![
                mk_table(
                    "main",
                    "z_child",
                    20, // >14 cols clamped
                    vec![ForeignKeyInfo {
                        column: "col_1".into(),
                        target_schema: "main".into(),
                        target_table: "a_root".into(),
                        target_column: "id".into(),
                    }],
                ),
                mk_table("main", "b_empty", 0, vec![]), // 0 cols clamped to 1 row
                mk_table("main", "a_root", 3, vec![]),
                mk_table("main", "c_mid", 2, vec![]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let diagram = ErDiagram::from_schemas(&schemas);
        // Sorted by FK count ascending, then name: a_root (0), b_empty (0), c_mid (0), z_child (1)
        let names: Vec<&str> = diagram
            .nodes
            .iter()
            .map(|n| n.table.name.as_str())
            .collect();
        assert_eq!(names, vec!["a_root", "b_empty", "c_mid", "z_child"]);
        // z_child is index 3 -> row 1 (y > row 0 y)
        assert!(diagram.nodes[3].y > diagram.nodes[0].y);
        // 0-col clamped to 1: 42 + 1*20 + 12 = 74
        assert_eq!(diagram.nodes[1].height, 74.0);
        // 20-col clamped to 14: 42 + 14*20 + 12 = 334
        assert_eq!(diagram.nodes[3].height, 334.0);
        // Empty data type sanitized to "any" in mermaid
        assert!(diagram.to_mermaid().contains("any col_1"));
    }

    #[test]
    fn handles_self_fk_cycles_deep_chains_cross_schema_dangling_and_xml_escaping() {
        // 7-deep chain (t0 <- t1 <- ... <- t6), plus self-FK, 2-cycle (cyc_a <-> cyc_b),
        // cross-schema FK, dangling FK, and XML special characters in names/types.
        let mut tables = Vec::new();
        for i in 0..7 {
            let fks = if i == 0 {
                vec![]
            } else {
                vec![ForeignKeyInfo {
                    column: "col_1".into(),
                    target_schema: "public".into(),
                    target_table: format!("t{}", i - 1),
                    target_column: "id".into(),
                }]
            };
            tables.push(mk_table("public", &format!("t{i}"), 2, fks));
        }

        // Self-FK table with special chars for XML & Mermaid escaping
        tables.push(TableInfo {
            schema: "public".into(),
            name: "emp<a&b>\"x".into(),
            kind: TableKind::Table,
            columns: vec![
                ColumnInfo {
                    name: "id".into(),
                    data_type: "INT".into(),
                    nullable: false,
                    is_primary_key: true,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
                ColumnInfo {
                    name: "mgr&id".into(),
                    data_type: "INT<1>".into(),
                    nullable: true,
                    is_primary_key: false,
                    default_value: None,
                    comment: None,
                    enum_values: Vec::new(),
                },
            ],
            foreign_keys: vec![
                ForeignKeyInfo {
                    column: "mgr&id".into(),
                    target_schema: "public".into(),
                    target_table: "emp<a&b>\"x".into(),
                    target_column: "id".into(),
                },
                ForeignKeyInfo {
                    column: "mgr&id".into(),
                    target_schema: "other".into(),
                    target_table: "ghost_table".into(),
                    target_column: "id".into(),
                },
            ],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        });

        // 2-cycle across schemas (also exercises both orthogonal routing directions)
        let schemas = vec![
            SchemaInfo {
                name: "public".into(),
                tables: tables.into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
            SchemaInfo {
                name: "billing".into(),
                tables: vec![
                    mk_table(
                        "billing",
                        "cyc_a",
                        2,
                        vec![ForeignKeyInfo {
                            column: "col_1".into(),
                            target_schema: "billing".into(),
                            target_table: "cyc_b".into(),
                            target_column: "id".into(),
                        }],
                    ),
                    mk_table(
                        "billing",
                        "cyc_b",
                        2,
                        vec![ForeignKeyInfo {
                            column: "col_1".into(),
                            target_schema: "billing".into(),
                            target_table: "cyc_a".into(),
                            target_column: "id".into(),
                        }],
                    ),
                    mk_table(
                        "billing",
                        "invoices",
                        2,
                        vec![ForeignKeyInfo {
                            column: "col_1".into(),
                            target_schema: "public".into(),
                            target_table: "t0".into(),
                            target_column: "id".into(),
                        }],
                    ),
                ]
                .into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
        ];

        let diagram = ErDiagram::from_schemas(&schemas);
        assert!(diagram.edges.iter().any(|e| e.to_table == "public.t0"));
        assert!(
            diagram
                .edges
                .iter()
                .any(|e| e.to_table == "other.ghost_table")
        );

        let svg = diagram.to_svg();
        assert!(svg.contains("emp&lt;a&amp;b&gt;&quot;x"));
        assert!(svg.contains("mgr&amp;id"));
        assert!(svg.contains("int&lt;1&gt;"));

        let mermaid = diagram.to_mermaid();
        assert!(mermaid.contains("emp_a_b__x"));

        let layout = diagram.compute_layered_layout();
        // 7-deep chain hits 5-layer cap
        assert!(layout.nodes.iter().all(|n| n.layer <= 5));
        assert!(layout.nodes.iter().any(|n| n.layer == 5));
        // Layout invariants: finite non-negative coords within canvas, 4 finite points per edge
        for n in &layout.nodes {
            assert!(n.x.is_finite() && n.x >= 0.0);
            assert!(n.y.is_finite() && n.y >= 0.0);
            assert!(n.x + n.width <= layout.canvas_width);
            assert!(n.y + n.height <= layout.canvas_height);
        }
        // Dangling FK to ghost_table is skipped in routed edges
        assert!(
            !layout
                .edges
                .iter()
                .any(|e| e.to_table == "other.ghost_table")
        );
        for e in &layout.edges {
            assert_eq!(e.points.len(), 4);
            for (px, py) in &e.points {
                assert!(px.is_finite() && py.is_finite());
            }
        }
        // Both routing directions exercised (t1->t0 goes right-to-left fx >= tx+tw; self-FK / cyc same-layer goes fx < tx+tw)
        let has_rtl = layout.edges.iter().any(|e| e.points[0].0 > e.points[3].0);
        let has_ltr = layout
            .edges
            .iter()
            .any(|e| e.points[0].0 != e.points[3].0 && e.points[0].0 > 0.0);
        assert!(has_rtl && has_ltr);

        let routed_svg = diagram.to_routed_svg();
        assert!(routed_svg.starts_with("<svg"));
        assert!(routed_svg.contains("<polyline"));
    }

    #[test]
    fn large_1500_table_schema_lays_out_and_routes_cleanly() {
        let mut tables = Vec::with_capacity(1500);
        for i in 0..1500usize {
            let fks = if i > 0 {
                vec![ForeignKeyInfo {
                    column: "parent_id".into(),
                    target_schema: "public".into(),
                    target_table: format!("tbl_{}", i / 3),
                    target_column: "id".into(),
                }]
            } else {
                vec![]
            };
            tables.push(mk_table("public", &format!("tbl_{i}"), 6, fks));
        }
        let schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let diagram = ErDiagram::from_schemas(&schemas);
        assert_eq!(diagram.nodes.len(), 1500);
        assert_eq!(diagram.edges.len(), 1499);

        let layout = diagram.compute_layered_layout();
        assert_eq!(layout.nodes.len(), 1500);
        assert_eq!(layout.edges.len(), 1499);
        assert!(layout.canvas_width > 600.0 && layout.canvas_height > 400.0);
    }

    #[test]
    fn focus_neighbors_filters_by_hop_distance() {
        let schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: vec![
                mk_table("public", "users", 2, vec![]),
                mk_table(
                    "public",
                    "orders",
                    3,
                    vec![ForeignKeyInfo {
                        column: "user_id".into(),
                        target_schema: "public".into(),
                        target_table: "users".into(),
                        target_column: "id".into(),
                    }],
                ),
                mk_table(
                    "public",
                    "order_items",
                    3,
                    vec![ForeignKeyInfo {
                        column: "order_id".into(),
                        target_schema: "public".into(),
                        target_table: "orders".into(),
                        target_column: "id".into(),
                    }],
                ),
                mk_table("public", "unrelated", 1, vec![]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let diagram = ErDiagram::from_schemas(&schemas);
        let one_hop = diagram.focus_neighbors("users", 1);
        assert_eq!(one_hop.nodes.len(), 2); // users + orders
        assert_eq!(one_hop.edges.len(), 1);
        let two_hop = diagram.focus_neighbors("users", 2);
        assert_eq!(two_hop.nodes.len(), 3); // users + orders + order_items
        assert_eq!(two_hop.edges.len(), 2);
    }

    #[test]
    fn focus_neighbors_matches_unqualified_fk_target_and_repacks_coords() {
        let schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: vec![
                mk_table("public", "aaa_unrelated", 1, vec![]),
                mk_table("public", "bbb_unrelated", 1, vec![]),
                mk_table("public", "ccc_unrelated", 1, vec![]),
                mk_table("public", "users", 2, vec![]),
                mk_table(
                    "public",
                    "orders",
                    3,
                    vec![ForeignKeyInfo {
                        column: "user_id".into(),
                        target_schema: "".into(),
                        target_table: "users".into(),
                        target_column: "id".into(),
                    }],
                ),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let diagram = ErDiagram::from_schemas(&schemas);
        let one_hop = diagram.focus_neighbors("public.users", 1);
        assert_eq!(one_hop.nodes.len(), 2);
        assert_eq!(one_hop.edges.len(), 1);
        // Repacked coordinates start near origin instead of preserving huge grid offsets.
        let min_x = one_hop
            .nodes
            .iter()
            .map(|n| n.x)
            .fold(f32::INFINITY, f32::min);
        let min_y = one_hop
            .nodes
            .iter()
            .map(|n| n.y)
            .fold(f32::INFINITY, f32::min);
        assert!(min_x < 40.0 && min_y < 40.0);
    }

    #[test]
    fn to_routed_svg_xml_escapes_table_ids() {
        let schemas = vec![SchemaInfo {
            name: "s&1".into(),
            tables: vec![mk_table("s&1", "a<b>c", 1, vec![])].into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let svg = ErDiagram::from_schemas(&schemas).to_routed_svg();
        assert!(svg.contains("s&amp;1.a&lt;b&gt;c"));
        assert!(!svg.contains("a<b>c"));
    }

    #[test]
    fn compute_layered_layout_normalizes_edges_and_anchors_to_column_rows() {
        let schemas = vec![SchemaInfo {
            name: "public".into(),
            tables: vec![
                mk_table("public", "orgs", 3, vec![]),
                mk_table(
                    "public",
                    "users",
                    4,
                    vec![ForeignKeyInfo {
                        column: "col_2".into(),
                        target_schema: "".into(),
                        target_table: "ORGS".into(),
                        target_column: "col_1".into(),
                    }],
                ),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let layout = ErDiagram::from_schemas(&schemas).compute_layered_layout();
        assert_eq!(layout.nodes.len(), 2);
        assert_eq!(layout.edges.len(), 1);
        let org = layout
            .nodes
            .iter()
            .find(|n| n.table_id == "public.orgs")
            .unwrap();
        let usr = layout
            .nodes
            .iter()
            .find(|n| n.table_id == "public.users")
            .unwrap();
        assert_eq!(org.layer, 0);
        assert!(usr.layer >= 1);
        let edge = &layout.edges[0];
        assert_eq!(edge.to_table, "public.orgs");
        // Verify start_y and end_y anchor to column rows rather than always box midpoint.
        let start_y = edge.points[0].1;
        let end_y = edge.points.last().unwrap().1;
        assert!((start_y - (usr.y + 42.0 + 2.0 * 20.0)).abs() < 1.0);
        assert!((end_y - (org.y + 42.0 + 1.0 * 20.0)).abs() < 1.0);
    }
}
