import Clutter from "gi://Clutter";
import GLib from "gi://GLib";
import Pango from "gi://Pango";
import St from "gi://St";

import * as Main from "resource:///org/gnome/shell/ui/main.js";

import { delay } from "./monitors.js";
import {
  previewContent,
  previewPlacement,
} from "./policy/attention-preview.js";

const HOVER_DELAY_MS = 300;

/** Construct before the indicator's captured-event handler stops presses. */
export class AttentionPreview {
  #button;
  #entry = null;
  #timer = 0;
  #dismissed = false;
  #card;
  #place;
  #ask;

  constructor(button) {
    this.#button = button;
    const card = new St.BoxLayout({
      style_class: "mimux-attention-preview",
      reactive: false,
      can_focus: false,
      visible: false,
    });
    if ("orientation" in card) {
      card.orientation = Clutter.Orientation.VERTICAL;
    } else {
      card.vertical = true;
    }
    this.#card = card;
    this.#place = new St.Label();
    this.#place.clutter_text.ellipsize = Pango.EllipsizeMode.MIDDLE;
    this.#ask = new St.Label({ style_class: "mimux-attention-preview-ask" });
    const text = this.#ask.clutter_text;
    text.single_line_mode = false;
    text.line_wrap = true;
    text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
    text.ellipsize = Pango.EllipsizeMode.END;
    card.add_child(this.#place);
    card.add_child(this.#ask);
    card.add_child(
      new St.Label({
        style_class: "mimux-attention-preview-hints",
        text: "Left-click to open session   ·   Right-click for menu",
      }),
    );
    Main.uiGroup.add_child(card);

    button.connectObject(
      "notify::hover",
      () => {
        this.#dismissed = false;
        this.#sync();
      },
      "notify::mapped",
      () => this.#sync(),
      "notify::allocation",
      () => {
        if (card.visible) {
          this.#position();
        }
      },
      "captured-event",
      (_button, event) => {
        const type = event.type();
        if (
          type === Clutter.EventType.BUTTON_PRESS ||
          type === Clutter.EventType.TOUCH_BEGIN
        ) {
          this.#dismiss();
        }
        return Clutter.EVENT_PROPAGATE;
      },
      "destroy",
      () => this.destroy(),
      card,
    );
    button.menu.connectObject(
      "open-state-changed",
      () => this.#dismiss(),
      card,
    );
  }

  setEntry(entry) {
    // On logout the panel can go away before the last focus change.
    if (!this.#card) {
      return;
    }
    if (!this.#card) {
      return;
    }
    this.#entry = entry ?? null;
    this.#sync();
  }

  destroy() {
    if (this.#card) {
      this.#hide();
      this.#card.destroy();
      this.#card = null;
    }
  }

  #dismiss() {
    this.#dismissed = true;
    this.#hide();
  }

  #hide() {
    if (this.#timer) {
      GLib.Source.remove(this.#timer);
      this.#timer = 0;
    }
    this.#card.hide();
  }

  #sync() {
    if (
      !this.#entry ||
      this.#dismissed ||
      !this.#button.mapped ||
      !this.#button.hover ||
      this.#button.menu.isOpen
    ) {
      this.#hide();
    } else if (this.#card.visible) {
      this.#show();
    } else if (!this.#timer) {
      this.#timer = delay(HOVER_DELAY_MS, () => {
        this.#timer = 0;
        this.#show();
      });
    }
  }

  #show() {
    const { place, ask, failed, review } = previewContent(this.#entry);
    this.#place.style_class = review
      ? "mimux-attention-preview-place"
      : failed
        ? "mimux-attention-preview-place mimux-attention-failed"
        : "mimux-attention-preview-place mimux-attention-waiting";
    this.#place.text = review ? `${place} · Completed question` : place;
    this.#ask.text = ask;
    this.#card.show();
    this.#position();
  }

  #position() {
    const monitor = Main.layoutManager.findMonitorForActor(this.#button);
    if (!monitor) {
      this.#hide();
      return;
    }
    const [x, y] = this.#button.get_transformed_position();
    const [width, height] = this.#button.get_transformed_size();
    this.#card.set_width(-1);
    const [, naturalWidth] = this.#card.get_preferred_width(-1);
    const placement = previewPlacement({
      button: { x, y, width, height },
      monitor,
      naturalWidth,
      scale: St.ThemeContext.get_for_stage(global.stage).scale_factor,
    });
    if (placement.width < naturalWidth) {
      this.#card.set_width(placement.width);
    }
    this.#card.set_position(placement.x, placement.y);
  }
}
