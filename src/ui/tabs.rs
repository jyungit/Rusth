use super::controls::*;
use super::*;

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Layout {
    pub(super) logo: bool,
    pub(super) vault: bool,
    pub(super) scrolling: bool,
    pub(super) width: Pixels,
    compression: f32,
}

impl Layout {
    pub(super) fn new(
        mut space: Pixels,
        logo_width: Pixels,
        vault_width: Pixels,
        arrow_width: Pixels,
        preferred: Pixels,
        minimum: Pixels,
    ) -> Self {
        // Test the fully compressed strip before giving up either fixed item.
        // The arrows only consume space once the tabs alone would overflow.
        let vault = minimum + logo_width + vault_width <= space + EPSILON;
        if vault {
            space -= vault_width;
        }
        let logo = minimum + logo_width <= space + EPSILON;
        if logo {
            space -= logo_width;
        }
        let scrolling = minimum > space + EPSILON;
        if scrolling {
            space -= arrow_width * 2.;
        }
        let compression = if preferred > minimum {
            ((preferred - space) / (preferred - minimum)).clamp(0., 1.)
        } else {
            0.
        };
        Self {
            logo,
            vault,
            scrolling,
            width: space.min(preferred).max(px(0.)),
            compression,
        }
    }

    // Every tab gives up the same fraction of its spare width. Short names
    // keep all their text even when long names need an ellipsis.
    pub(super) fn fit(self, preferred: Pixels, minimum: Pixels) -> Pixels {
        preferred - (preferred - minimum) * self.compression
    }
}

// GPUI rounds the scroll limit to two decimal places, even at fractional DPI.
const EPSILON: Pixels = px(0.1);

fn can_scroll(scroll: &ScrollHandle, right: bool) -> bool {
    let x = -scroll.offset().x;
    if right {
        x < scroll.max_offset().x - EPSILON
    } else {
        x > EPSILON
    }
}

fn scroll_one(scroll: &ScrollHandle, right: bool) {
    let viewport = scroll.bounds();
    let offset = scroll.offset();
    let mut items = 0..scroll.children_count();
    // Ignore slivers clipped off a mostly visible tab, especially its transparent
    // corners. A click should bring a new tab into view whenever one remains.
    let center = |i| scroll.bounds_for_item(i).unwrap().center().x + offset.x;
    let target = if right {
        items
            .find(|&i| center(i) > viewport.right())
            .unwrap_or_else(|| scroll.children_count().saturating_sub(1))
    } else {
        items.rfind(|&i| center(i) < viewport.left()).unwrap_or(0)
    };
    scroll.scroll_to_item(target);
}

impl Rusth {
    pub(super) fn tab_group(
        &self,
        tabs: Stateful<Div>,
        arrow_width: Pixels,
        height: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let group = row().flex_shrink_0();
        if !self.tab_layout.scrolling {
            return group.child(tabs);
        }
        let p = self.p;
        let arrow = |right: bool| {
            let scroll = self.tab_scroll.clone();
            let (hint, glyph) = if right {
                ("向右滚动标签页", "triangle-right")
            } else {
                ("向左滚动标签页", "triangle-left")
            };
            let button = row();
            #[cfg(feature = "smoke")]
            let button = button.child(super::smoke::track_control(hint.into()));
            button
                .id(hint)
                .role(Role::Button)
                .aria_label(hint)
                .w(arrow_width)
                .h(height)
                .flex_shrink_0()
                .on_hover(cx.listener(|_, _, _, c| c.notify()))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |a, _, _, c| {
                    // Accept rapid consecutive clicks without switching sessions.
                    c.stop_propagation();
                    if can_scroll(&a.tab_scroll, right) {
                        scroll_one(&a.tab_scroll, right);
                        c.notify();
                    }
                }))
                // The offset is final only after the strip has been prepainted.
                // Read it at paint time so both arrows reflect this frame.
                .child(
                    canvas(
                        |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
                        move |bounds, hitbox, w, c| {
                            let enabled = can_scroll(&scroll, right);
                            if enabled {
                                w.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                                if hitbox.is_hovered(w) {
                                    w.paint_quad(fill(bounds, rgb(p.hover)).corner_radii(px(6.)));
                                }
                            }
                            let color =
                                Hsla::from(rgb(p.dim)).opacity(if enabled { 1. } else { 0.35 });
                            // Lower only the glyph by one device pixel at any display scale.
                            let mut center = bounds.center();
                            center.y += px(1.) / w.scale_factor();
                            let _ = w.paint_svg(
                                Bounds::centered_at(center, size(px(16.), px(16.))),
                                glyph.into(),
                                Some(icon(glyph)),
                                Default::default(),
                                color,
                                c,
                            );
                        },
                    )
                    .size_full(),
                )
                .tooltip(move |_, c| c.new(|_| Hint(hint.into(), p)).into())
        };
        group.child(arrow(false)).child(tabs).child(arrow(true))
    }
}

#[cfg(test)]
mod tests {
    use super::{px, Layout};

    fn layout(space: f32) -> Layout {
        Layout::new(px(space), px(70.), px(90.), px(26.), px(600.), px(400.))
    }

    #[test]
    fn hide_fixed_items_only_after_tabs_reach_their_minimum() {
        for (space, vault, logo, scrolling, width) in [
            (900., true, true, false, 600.),
            (660., true, true, false, 500.),
            (560., true, true, false, 400.),
            (559., false, true, false, 489.),
            (470., false, true, false, 400.),
            (469., false, false, false, 469.),
            (400., false, false, false, 400.),
            (399., false, false, true, 347.),
        ] {
            let l = layout(space);
            assert_eq!(
                (l.vault, l.logo, l.scrolling),
                (vault, logo, scrolling),
                "{space}"
            );
            assert_eq!(l.width, px(width));
        }
    }

    #[test]
    fn distribute_compression_by_spare_width_and_stop_at_the_minimum() {
        for (space, expected) in [(800., 240.), (660., 180.), (560., 120.), (300., 120.)] {
            let l = layout(space);
            assert_eq!(l.fit(px(240.), px(120.)), px(expected));
            assert_eq!(l.fit(px(32.), px(32.)), px(32.));
        }
    }

    #[test]
    fn empty_strip_leaves_the_library_and_logo_visible() {
        let l = Layout::new(px(620.), px(70.), px(90.), px(26.), px(0.), px(0.));
        assert!(l.vault && l.logo && !l.scrolling);
        assert_eq!(l.width, px(0.));
        assert_eq!(l.fit(px(12.), px(6.)), px(12.));
    }
}
