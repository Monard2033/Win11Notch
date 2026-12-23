//! Pure-Rust CSS Flexbox & CSS Grid layout bridge over Direct2D (`taffy`).
//!
//! Lets UI renderers express layouts declaratively with CSS concepts (`flex-direction`,
//! `gap`, `flex-grow`, `grid-template-columns`, `grid-column: span N`, `padding`) and
//! resolves absolute screen-space [`LayoutRect`] coordinates ready for Direct2D draw
//! calls and hit-testing — zero runtime overhead, 240Hz-friendly.

use std::collections::HashMap;

pub use taffy::prelude::{
    fr, length, percent, repeat, span, AvailableSpace, Dimension, Display, FlexDirection, Line,
    NodeId, Rect, Size, Style,
};
use taffy::TaffyTree;

/// Absolute screen-space rectangle resolved from a `taffy` layout pass.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LayoutRect {
    #[inline]
    #[allow(dead_code)]
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    #[inline]
    #[allow(dead_code)]
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    #[inline]
    #[allow(dead_code)]
    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }

    #[inline]
    #[allow(dead_code)]
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }
}

/// Resolved absolute rects for every node in a computed [`CssTree`].
pub struct ComputedLayout {
    rects: HashMap<NodeId, LayoutRect>,
}

impl ComputedLayout {
    /// Returns the absolute screen-space [`LayoutRect`] for `node`.
    #[inline]
    pub fn rect(&self, node: NodeId) -> LayoutRect {
        self.rects.get(&node).copied().unwrap_or_default()
    }
}

/// Lightweight declarative CSS Flexbox / Grid builder backed by [`TaffyTree`].
pub struct CssTree {
    tree: TaffyTree<()>,
}

impl CssTree {
    pub fn new() -> Self {
        let mut tree = TaffyTree::new();
        // Direct2D renders sub-pixel f32 coordinates cleanly; disabling integer pixel
        // rounding eliminates 1px jitter during 240Hz spring animations.
        tree.disable_rounding();
        Self { tree }
    }

    #[inline]
    pub fn leaf(&mut self, style: Style) -> NodeId {
        self.tree.new_leaf(style).expect("taffy leaf allocation")
    }

    #[inline]
    pub fn container(&mut self, style: Style, children: &[NodeId]) -> NodeId {
        self.tree
            .new_with_children(style, children)
            .expect("taffy container allocation")
    }

    /// `display: flex; flex-direction: row; gap: <gap>px;`
    pub fn row(&mut self, gap: f32, style_overrides: Style, children: &[NodeId]) -> NodeId {
        let mut style = style_overrides;
        style.display = Display::Flex;
        style.flex_direction = FlexDirection::Row;
        style.gap = Size {
            width: length(gap),
            height: length(gap),
        };
        self.container(style, children)
    }

    /// `display: flex; flex-direction: column; gap: <gap>px;`
    pub fn col(&mut self, gap: f32, style_overrides: Style, children: &[NodeId]) -> NodeId {
        let mut style = style_overrides;
        style.display = Display::Flex;
        style.flex_direction = FlexDirection::Column;
        style.gap = Size {
            width: length(gap),
            height: length(gap),
        };
        self.container(style, children)
    }

    /// `display: grid; grid-template-columns: repeat(cols, 1fr); grid-template-rows: repeat(rows, 1fr);`
    pub fn grid(
        &mut self,
        cols: u16,
        rows: u16,
        col_gap: f32,
        row_gap: f32,
        style_overrides: Style,
        children: &[NodeId],
    ) -> NodeId {
        let mut style = style_overrides;
        style.display = Display::Grid;
        style.grid_template_columns = vec![repeat(cols, vec![fr(1.0_f32)])];
        style.grid_template_rows = vec![repeat(rows, vec![fr(1.0_f32)])];
        style.gap = Size {
            width: length(col_gap),
            height: length(row_gap),
        };
        self.container(style, children)
    }

    /// Computes layout for `root` inside `(origin_x, origin_y, width, height)` and resolves
    /// absolute screen coordinates for every node in the tree.
    pub fn compute(
        &mut self,
        root: NodeId,
        origin_x: f32,
        origin_y: f32,
        width: f32,
        height: f32,
    ) -> ComputedLayout {
        let available = Size {
            width: AvailableSpace::Definite(width.max(0.0)),
            height: AvailableSpace::Definite(height.max(0.0)),
        };
        let _ = self.tree.compute_layout(root, available);
        let mut rects = HashMap::new();
        self.collect_abs(root, origin_x, origin_y, &mut rects);
        ComputedLayout { rects }
    }

    fn collect_abs(
        &self,
        node: NodeId,
        parent_x: f32,
        parent_y: f32,
        out: &mut HashMap<NodeId, LayoutRect>,
    ) {
        if let Ok(layout) = self.tree.layout(node) {
            let abs_x = parent_x + layout.location.x;
            let abs_y = parent_y + layout.location.y;
            out.insert(
                node,
                LayoutRect {
                    x: abs_x,
                    y: abs_y,
                    w: layout.size.width,
                    h: layout.size.height,
                },
            );
            if let Ok(children) = self.tree.children(node) {
                for child in children {
                    self.collect_abs(child, abs_x, abs_y, out);
                }
            }
        }
    }
}

/// `flex: <grow> 1 0%;` (fills available axis space evenly).
pub fn flex_item(grow: f32) -> Style {
    Style {
        flex_grow: grow,
        flex_shrink: 1.0,
        flex_basis: Dimension::Length(0.0),
        ..Default::default()
    }
}

/// Fixed width (`width: <w>px; height: 100%;`), does not shrink.
pub fn fixed_width(w: f32) -> Style {
    Style {
        size: Size {
            width: length(w),
            height: percent(1.0_f32),
        },
        flex_shrink: 0.0,
        ..Default::default()
    }
}

/// Fixed height (`width: 100%; height: <h>px;`), does not shrink.
#[allow(dead_code)]
pub fn fixed_height(h: f32) -> Style {
    Style {
        size: Size {
            width: percent(1.0_f32),
            height: length(h),
        },
        flex_shrink: 0.0,
        ..Default::default()
    }
}

/// Fixed width and height (`width: <w>px; height: <h>px;`), does not shrink.
#[allow(dead_code)]
pub fn fixed_size(w: f32, h: f32) -> Style {
    Style {
        size: Size {
            width: length(w),
            height: length(h),
        },
        flex_shrink: 0.0,
        ..Default::default()
    }
}

/// Full-size (`width: 100%; height: 100%;`).
#[allow(dead_code)]
pub fn fill_parent() -> Style {
    Style {
        size: Size {
            width: percent(1.0_f32),
            height: percent(1.0_f32),
        },
        ..Default::default()
    }
}

/// Grid child spanning `col_span` columns and `row_span` rows (`grid-column: span N; grid-row: span M;`).
pub fn grid_span(col_span: u16, row_span: u16) -> Style {
    Style {
        grid_column: Line {
            start: taffy::GridPlacement::Auto,
            end: span(col_span),
        },
        grid_row: Line {
            start: taffy::GridPlacement::Auto,
            end: span(row_span),
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_like_flexbox_and_grid_layout_resolves_without_overlap() {
        let mut css = CssTree::new();

        // Left: 3 equal vertical sliders (2 brightness + 1 volume) in a 207px-wide flex row
        let s1 = css.leaf(flex_item(1.0));
        let s2 = css.leaf(flex_item(1.0));
        let s3 = css.leaf(flex_item(1.0));
        let sliders = css.row(7.0, fixed_width(207.0), &[s1, s2, s3]);

        // Right: 3x2 CSS Grid with 2-col spanning VPN card + 4 single tiles
        let vpn = css.leaf(grid_span(2, 1));
        let dark = css.leaf(Style::default());
        let mic = css.leaf(Style::default());
        let sound = css.leaf(Style::default());
        let battery = css.leaf(Style::default());
        let grid = css.grid(
            3,
            2,
            7.0,
            7.0,
            flex_item(1.0),
            &[vpn, dark, mic, sound, battery],
        );

        let body = css.row(8.0, flex_item(1.0), &[sliders, grid]);

        // Bottom power-plan bar: 3 equal flex items
        let p0 = css.leaf(flex_item(1.0));
        let p1 = css.leaf(flex_item(1.0));
        let p2 = css.leaf(flex_item(1.0));
        let power = css.row(0.0, fixed_height(30.0), &[p0, p1, p2]);

        let root = css.col(
            8.0,
            Size::from_percent(1.0, 1.0).into_style(),
            &[body, power],
        );
        let res = css.compute(root, 16.0, 44.0, 480.0, 210.0);

        let r_s1 = res.rect(s1);
        let r_s2 = res.rect(s2);
        let r_vpn = res.rect(vpn);
        let r_dark = res.rect(dark);
        let r_mic = res.rect(mic);
        let r_power = res.rect(power);

        // Sliders are equal width and non-overlapping
        assert!((r_s1.w - r_s2.w).abs() < 0.5);
        assert!(r_s2.x >= r_s1.right() + 6.5);
        // VPN card spans 2 grid columns + 1 gap
        assert!((r_vpn.w - (r_dark.w * 2.0 + 7.0)).abs() < 1.0);
        // Second row starts below first row + gap
        assert!(r_mic.y >= r_vpn.bottom() + 6.5);
        // Power bar sits cleanly at the bottom
        assert!((r_power.h - 30.0).abs() < 0.5);
        assert!((r_power.bottom() - (44.0 + 210.0)).abs() < 0.5);
    }
}

trait IntoStyle {
    fn into_style(self) -> Style;
}

impl IntoStyle for Size<Dimension> {
    fn into_style(self) -> Style {
        Style {
            size: self,
            ..Default::default()
        }
    }
}
