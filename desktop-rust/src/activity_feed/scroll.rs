use super::*;
use gpui_component::scroll::ScrollbarHandle;

/// GPUI's default variable-height scrollbar only accounts for measured
/// rows. A 500-row inbox used to look like it had just 8 entries, and a
/// thumb drag could only reach those 8. Use a logical position for the
/// collapsed cards; the single open card may be much taller than a page.
#[derive(Clone)]
pub(super) struct Track {
    list: ListState,
    expanded: Option<usize>,
}

#[derive(Clone, Copy)]
struct Layout {
    count: usize,
    open: usize,
    extra: f32,
}

pub(super) const ROW_HEIGHT: f32 = 65.;

impl Layout {
    const CARD: f32 = ROW_HEIGHT;
    fn y(self, item: usize) -> f32 {
        Self::CARD * item as f32 + if item > self.open { self.extra } else { 0. }
    }
    fn locate(self, y: f32) -> ListOffset {
        let before = self.y(self.open);
        let normal = if y <= before {
            y
        } else {
            (y - self.extra).max(before)
        };
        let index = ((normal / Self::CARD) as usize).min(self.count);
        ListOffset {
            item_ix: index,
            offset_in_item: px((y - self.y(index)).max(0.)),
        }
    }
}

impl Track {
    fn layout(&self) -> Layout {
        let n = self.list.item_count();
        let open = self.expanded.unwrap_or(n);
        let extra = self
            .expanded
            .and_then(|i| self.list.bounds_for_item(i))
            .map_or(0., |bounds| {
                (f32::from(bounds.size.height) - Layout::CARD).max(0.)
            });
        Layout {
            count: n,
            open,
            extra,
        }
    }
    fn height(&self) -> Pixels {
        let viewport = self.list.viewport_bounds().size.height;
        let layout = self.layout();
        if layout.count as f32 * Layout::CARD <= f32::from(viewport) + 125. {
            return viewport + self.list.max_offset_for_scrollbar().height;
        }
        px(layout.y(layout.count)).max(viewport)
    }
}

impl ScrollbarHandle for Track {
    fn content_size(&self) -> Size<Pixels> {
        size(self.list.viewport_bounds().size.width, self.height())
    }
    fn offset(&self) -> Point<Pixels> {
        let top = self.list.logical_scroll_top();
        let pos = px(self.layout().y(top.item_ix)) + top.offset_in_item;
        point(
            px(0.),
            -pos.min(self.height() - self.list.viewport_bounds().size.height),
        )
    }
    fn set_offset(&self, value: Point<Pixels>) {
        let y = (-value.y).max(px(0.));
        let end = self.height() - self.list.viewport_bounds().size.height;
        let position = if end > px(0.) && y + px(0.5) >= end {
            ListOffset {
                item_ix: self.list.item_count(),
                offset_in_item: px(0.),
            }
        } else {
            self.layout().locate(f32::from(y))
        };
        self.list.scroll_to(position);
    }
}

impl ActivityFeed {
    pub(super) fn track(&self) -> Track {
        let expanded = self.expanded.as_ref().and_then(|open| {
            self.pages.iter().find_map(|(page, rows)| {
                rows.iter()
                    .position(|v| v.id == open.head)
                    .map(|i| page * PAGE + i)
            })
        });
        Track {
            list: self.state.clone(),
            expanded,
        }
    }
    pub(crate) fn page_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.lookup.is_some() || self.refreshing || self.len == 0 {
            return false;
        }
        let track = self.track();
        let viewport = self.state.viewport_bounds().size.height;
        let Some(y) = page_target(
            event,
            -track.offset().y,
            viewport,
            track.height() - viewport,
        ) else {
            return false;
        };
        self.back_to_top.cancel();
        track.set_offset(point(px(0.), -y));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;
    use gpui::px;
    #[test]
    fn offsets_round_trip_across_an_expanded_conversation_and_uncached_pages() {
        for (open, extra) in [(0, 1245.), (44, 2340.), (599, 120.), (600, 0.)] {
            let layout = Layout {
                count: 600,
                open,
                extra,
            };
            for index in 0..600 {
                let top = layout.y(index);
                let at = layout.locate(top);
                assert_eq!(at.item_ix, index);
                assert_eq!(at.offset_in_item, px(0.));
                let last = layout.locate(layout.y(index + 1) - 1.);
                assert_eq!(last.item_ix, index);
                assert_eq!(px(top) + last.offset_in_item, px(layout.y(index + 1) - 1.));
            }
        }
    }
}
