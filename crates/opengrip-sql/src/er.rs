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
                    }],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: Some(3),
                    comment: None,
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
                        },
                        ColumnInfo {
                            name: "org_id".to_string(),
                            data_type: "INTEGER".to_string(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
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
                },
            ],
            routines: vec![],
            sequences: vec![],
        }];

        let diagram = ErDiagram::from_schemas(&schemas);
        assert_eq!(diagram.nodes.len(), 2);
        assert_eq!(diagram.edges.len(), 1);
        let mermaid = diagram.to_mermaid();
        assert!(mermaid.contains("organizations ||--o{ projects"));
        let svg = diagram.to_svg();
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("organizations"));
    }
}
