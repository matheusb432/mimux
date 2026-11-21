// The frames of a watched window, as the session extension records them for a benchmark: a frame
// is the first damage the window's surfaces commit after a stage paint, timed in microseconds of
// the monotonic clock, so several commits that one paint shows, such as a subsurface's and its
// parent's, count once.

/** Frames a record keeps before it drops the oldest half. */
export const FRAMES_MAX = 100_000;

export class FrameRecord {
  /** Ascending commit times. */
  #frames = [];
  #damagedSincePaint = false;
  #framesMax;

  constructor(framesMax = FRAMES_MAX) {
    this.#framesMax = framesMax;
  }

  /** Takes a commit with damage at `nowUs`; true when it starts a frame. */
  damaged(nowUs) {
    if (this.#damagedSincePaint) {
      return false;
    }
    this.#damagedSincePaint = true;
    if (this.#frames.length >= this.#framesMax) {
      this.#frames.splice(0, Math.ceil(this.#framesMax / 2));
    }
    this.#frames.push(nowUs);
    return true;
  }

  /** Ends the frame a stage paint showed: its commit time, or 0 when the paint showed none. */
  painted() {
    if (!this.#damagedSincePaint) {
      return 0;
    }
    this.#damagedSincePaint = false;
    return this.#frames[this.#frames.length - 1];
  }

  /** The first frame at or after `sinceUs`, or 0. */
  since(sinceUs) {
    for (let index = this.#frames.length - 1; index >= 0; index--) {
      if (this.#frames[index] < sinceUs) {
        return this.#frames[index + 1] ?? 0;
      }
    }
    return this.#frames[0] ?? 0;
  }

  /** How many frames fall from `fromUs` to `toUs`, both included. */
  count(fromUs, toUs) {
    return this.#frames.filter(
      (frameUs) => frameUs >= fromUs && frameUs <= toUs,
    ).length;
  }
}
