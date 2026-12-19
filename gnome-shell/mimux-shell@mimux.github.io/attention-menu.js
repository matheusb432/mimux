import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Pango from "gi://Pango";
import St from "gi://St";

import * as PopupMenu from "resource:///org/gnome/shell/ui/popupMenu.js";

import { menuSections, SNOOZE_MINUTES } from "./policy/attention-menu.js";

function box(name, vertical = false) {
  const layout = new St.BoxLayout({
    style_class: `mimux-attention-${name}`,
    x_expand: true,
  });
  if (vertical) {
    if ("orientation" in layout) {
      layout.orientation = Clutter.Orientation.VERTICAL;
    } else {
      layout.vertical = true;
    }
  }
  return layout;
}

function label(name, text) {
  return new St.Label({
    style_class: `mimux-attention-${name}`,
    y_align: Clutter.ActorAlign.CENTER,
    text,
  });
}

function button(name, child, onClick) {
  const action = new St.Button({
    style_class: `mimux-attention-button mimux-attention-${name}`,
    can_focus: true,
    child,
  });
  action.connect("clicked", onClick);
  return action;
}

function opener(row, show) {
  const lines = box("summary", true);
  const header = box("header");
  const { projectIcon } = row.entry;
  const icon = new St.Icon({
    style_class: "mimux-attention-project",
    gicon: projectIcon?.length
      ? Gio.BytesIcon.new(new GLib.Bytes(projectIcon))
      : Gio.ThemedIcon.new("utilities-terminal-symbolic"),
    y_align: Clutter.ActorAlign.CENTER,
  });
  if (row.color) {
    icon.style = `color: ${row.color};`;
  }
  header.add_child(icon);
  const place = label("row-place", row.place);
  place.x_expand = true;
  place.clutter_text.ellipsize = Pango.EllipsizeMode.MIDDLE;
  header.add_child(place);
  header.add_child(label("maker", row.entry.maker));
  header.add_child(label("age", row.age));
  lines.add_child(header);

  const request = box("request");
  const category = label("category", row.category);
  category.y_align = Clutter.ActorAlign.START;
  request.add_child(category);
  const ask = label("row-ask", row.ask);
  ask.x_expand = true;
  ask.clutter_text.single_line_mode = false;
  ask.clutter_text.line_wrap = true;
  ask.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
  ask.clutter_text.ellipsize = Pango.EllipsizeMode.END;
  request.add_child(ask);
  lines.add_child(request);

  const open = button("row", lines, () => {
    const event = Clutter.get_current_event();
    const type = event?.type();
    const pointer =
      type === Clutter.EventType.BUTTON_RELEASE ||
      type === Clutter.EventType.BUTTON_PRESS;
    show(row.entry, pointer ? event.get_button() : null);
  });
  open.x_expand = true;
  open.button_mask |=
    (St.ButtonMask.MIDDLE ?? St.ButtonMask.TWO) |
    (St.ButtonMask.SECONDARY ?? St.ButtonMask.THREE);
  open.accessible_name = [
    row.place,
    row.entry.maker,
    row.category,
    row.ask,
  ].join(" ");
  return open;
}

function deferrals(entry, actions) {
  const bar = box("deferrals");
  bar.visible = false;
  bar.add_child(
    button("skip", label("action", "Skip"), () => actions.skip(entry)),
  );
  bar.add_child(label("hint", "Snooze"));
  for (const minutes of SNOOZE_MINUTES) {
    bar.add_child(
      button("snooze", label("action", `${minutes}m`), () =>
        actions.snooze(entry, minutes),
      ),
    );
  }
  return bar;
}

function menuEntry(row, actions) {
  const { entry } = row;
  const item = box("entry", true);
  item.add_style_class_name(`mimux-attention-${entry.kind}`);
  const main = box("main");
  item.add_child(main);
  main.add_child(opener(row, actions.show));
  if (row.wakeIn) {
    const wake = box("wake-label", true);
    wake.x_expand = false;
    wake.add_child(label("hint", `In ${row.wakeIn}`));
    wake.add_child(label("action", "Wake now"));
    main.add_child(button("wake", wake, () => actions.wake(entry)));
    return item;
  }

  const bar = deferrals(entry, actions);
  const more = button(
    "more",
    new St.Icon({ icon_name: "view-more-horizontal-symbolic", icon_size: 16 }),
    () => {
      bar.visible = !bar.visible;
    },
  );
  more.accessible_name = "Skip or snooze";
  more.y_align = Clutter.ActorAlign.START;
  main.add_child(more);
  if (row.answers.length) {
    const answers = box("answers", entry.kind === "question");
    for (const { key, label: text } of row.answers) {
      answers.add_child(
        button("answer", label("action", text), () =>
          actions.answer(entry, key),
        ),
      );
    }
    item.add_child(answers);
  }
  item.add_child(bar);
  return item;
}

export function renderAttentionMenu(
  menu,
  { entries, snoozed, show, answer, skip, snooze, wake, openInbox },
) {
  // Keep keyboard focus inside the open popup while replacing its buttons.
  const focus = global.stage.get_key_focus();
  if (menu.isOpen && focus && menu.box.contains(focus)) {
    menu.actor.grab_key_focus();
  }
  menu.removeAll();
  const sections = menuSections(entries, snoozed, Date.now());
  const list = box("list", true);
  if (!sections.length) {
    list.add_child(label("heading", "Nothing needs you"));
  }
  const actions = {
    show(entry, pointer) {
      menu.close();
      show(entry, pointer);
    },
    answer(entry, key) {
      menu.close();
      answer(entry, key);
    },
    skip,
    snooze,
    wake,
  };
  for (const { title, rows } of sections) {
    list.add_child(label("heading", `${title}   ${rows.length}`));
    for (const row of rows) {
      list.add_child(menuEntry(row, actions));
    }
  }
  // A passive container keeps Shell's menu-item gesture off the individual buttons.
  const body = new PopupMenu.PopupBaseMenuItem({
    reactive: false,
    can_focus: false,
    style_class: "mimux-attention-body",
  });
  const scroll = new St.ScrollView({
    style_class: "mimux-attention-scroll",
    hscrollbar_policy: St.PolicyType.NEVER,
    vscrollbar_policy: St.PolicyType.AUTOMATIC,
    x_expand: true,
  });
  scroll.set_child(list);
  body.add_child(scroll);
  menu.addMenuItem(body);
  const footer = menu.addAction(
    "Open inbox",
    () => openInbox(),
    "mail-unread-symbolic",
  );
  footer.add_style_class_name("mimux-attention-inbox");
}
