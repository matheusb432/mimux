//! The session window's top bar, after the Agents sidebar's glass: its header and tab row as one
//! band of smoked glass over the terminal's top edge. The content beneath runs up under the band,
//! so the terminal draws its custom shader picture there and blurs it as it does beneath the
//! sidebar, while the window keeps the terminal's grid, the cards over the stage, the Agents
//! column, and the side panel slot below the band. The band's height follows the rows', which
//! the fonts' scale sets, and the window hears each change.

use gtk4::{gdk, prelude::*};

/// The band's style class, which [the glass look](crate::glass_look) tints.
pub(crate) const TOP_BAR_CSS_CLASS: &str = "window-top-bar";
/// The style class of the view holding the band, whose stylesheet rule keeps a GTK theme from
/// painting the view's bar container beneath the band.
const TOP_BAR_VIEW_CSS_CLASS: &str = "window-top-bar-view";

/// `rows`, stacked in order, as one band over `content`'s top edge, with `content` running up
/// beneath it; `changed` hears the band's height in logical pixels whenever it changes.
pub(crate) fn new(
    rows: &[&gtk4::Widget],
    content: &impl IsA<gtk4::Widget>,
    changed: impl Fn(u32) + 'static,
) -> libadwaita::ToolbarView {
    let band = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes([TOP_BAR_CSS_CLASS])
        .build();
    for row in rows {
        band.append(*row);
    }
    let view = libadwaita::ToolbarView::builder()
        .css_classes([TOP_BAR_VIEW_CSS_CLASS])
        .extend_content_to_top_edge(true)
        .content(content)
        .build();
    view.add_top_bar(&band);
    view.connect_top_bar_height_notify(move |view| changed(height(view)));
    view
}

/// The band's height in logical pixels.
pub(crate) fn height(view: &libadwaita::ToolbarView) -> u32 {
    view.top_bar_height().unsigned_abs()
}

/// Lays each of `stage`'s overlays that no earlier placement claims below `view`'s band, as the
/// cards over the stage; connect it after the placements that claim their own overlays, such as
/// the Agents column's.
pub(crate) fn keep_overlays_below(view: &libadwaita::ToolbarView, stage: &gtk4::Overlay) {
    let view = view.downgrade();
    stage.connect_get_child_position(move |stage, child| {
        let top = view.upgrade()?.top_bar_height().clamp(0, stage.height());
        if top == 0 {
            return None;
        }
        let (width, height) = (stage.width(), stage.height() - top);
        // GTK expects a widget measured before it is allocated. The overlay's own placement
        // measures, and this one replaces it.
        child.measure(gtk4::Orientation::Horizontal, -1);
        child.measure(gtk4::Orientation::Vertical, width);
        Some(gdk::Rectangle::new(0, top, width, height))
    });
}
