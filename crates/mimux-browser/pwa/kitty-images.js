// Kitty virtual placements are ordinary text cells. Their position changes with reflow,
// scrolling and redraws, independently of where the image was transmitted.
globalThis.MimuxKittyImages = (() => {
  const marker = '\u{10eeee}';
  // Index in the protocol's rowcolumn-diacritics.txt encodes the row, column or high ID byte.
  // https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders
  const marks = new Map();
  for (const range of `305 30d-30e 310 312 33d-33f 346 34a-34c 350-352 357 35b 363-36f 483-487
    592-595 597-599 59c-5a1 5a8-5a9 5ab-5ac 5af 5c4 610-617 657-65b 65d-65e 6d6-6dc 6df-6e2
    6e4 6e7-6e8 6eb-6ec 730 732-733 735-736 73a 73d 73f-741 743 745 747 749-74a 7eb-7f1 7f3
    816-819 81b-823 825-827 829-82d 951 953-954 f82-f83 f86-f87 135d-135f 17dd 193a 1a17
    1a75-1a7c 1b6b 1b6d-1b73 1cd0-1cd2 1cda-1cdb 1ce0 1dc0-1dc1 1dc3-1dc9 1dcb-1dcc
    1dd1-1de6 1dfe 20d0-20d1 20d4-20d7 20db-20dc 20e1 20e7 20e9 20f0 2cef-2cf1 2de0-2dff
    a66f a67c-a67d a6f0-a6f1 a8e0-a8f1 aab0 aab2-aab3 aab7-aab8 aabe-aabf aac1 fe20-fe26
    10a0f 10a38 1d185-1d189 1d1aa-1d1ad 1d242-1d244`.split(/\s+/)) {
    const [first, last = first] = range.split('-').map(value => parseInt(value, 16));
    for (let code = first; code <= last; code++) marks.set(String.fromCodePoint(code), marks.size);
  }

  const pixelsMax = 4 * 1024 * 1024;
  const encodedBytesMax = 8 * 1024 * 1024;
  const dimension = n => Number.isInteger(n) && n > 0 && n <= 8192;

  function decodeBase64(base64) {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function decode(upload) {
    const { f = '32', s, v } = upload.fields;
    const base64 = upload.chunks.join('');
    const bytes = Uint8Array.fromBase64 ? Uint8Array.fromBase64(base64) : decodeBase64(base64);
    if (f === '100') {
      const header = new DataView(bytes.buffer);
      if (bytes.length < 24 || header.getUint32(0) !== 0x89504e47 ||
          header.getUint32(4) !== 0x0d0a1a0a || header.getUint32(8) !== 13 ||
          header.getUint32(12) !== 0x49484452) return;
      const width = header.getUint32(16), height = header.getUint32(20);
      if (dimension(width) && dimension(height) && width * height <= pixelsMax) {
        return { source: new Blob([bytes], { type: 'image/png' }), pixels: width * height };
      }
      return;
    }
    const width = Number(s), height = Number(v);
    if (!dimension(width) || !dimension(height) || !['24', '32'].includes(f)) return;
    const stride = Number(f) / 8;
    if (bytes.length !== width * height * stride) return;
    const rgba = new Uint8ClampedArray(width * height * 4);
    if (stride === 4) rgba.set(bytes);
    else {
      for (let i = 0, j = 0; i < bytes.length; i += 3, j += 4) {
        rgba[j] = bytes[i];
        rgba[j + 1] = bytes[i + 1];
        rgba[j + 2] = bytes[i + 2];
        rgba[j + 3] = 255;
      }
    }
    return { source: new ImageData(rgba, width, height), pixels: width * height };
  }

  function place(image, fields) {
    const columns = Number(fields.c), rows = Number(fields.r);
    if (fields.U === '1' && dimension(columns) && dimension(rows)) {
      image.columns = columns;
      image.rows = rows;
    }
  }

  return class MimuxKittyImages {
    images = new Map();
    pixels = 0;
    encodedBytes = 0;

    activate(terminal) {
      this.terminal = terminal;
      this.listeners = [
        terminal.parser.registerApcHandler({final: 'G'}, data => this.command(data)),
        terminal.parser.registerEscHandler({final: 'c'}, () => { this.clear(); return false; }),
        terminal.onRender(({start, end}) => this.paint(start, end)),
      ];
    }

    dispose() {
      for (const listener of this.listeners) listener.dispose();
      this.terminal = undefined;
      this.clear();
    }

    remove(id) {
      const image = this.images.get(id);
      if (!image) return;
      this.pixels -= image.pixels;
      this.encodedBytes -= image.encodedBytes;
      image.encodedBytes = 0;
      image.bitmap?.close();
      this.images.delete(id);
    }

    clear() {
      this.pending = undefined;
      for (const id of this.images.keys()) this.remove(id);
      this.canvas?.remove();
      this.canvas = undefined;
    }

    command(data) {
      const previous = this.pending;
      this.pending = undefined;
      const separator = data.indexOf(';');
      const header = separator < 0 ? data : data.slice(0, separator);
      if (header.length > 512) return true;
      const fields = Object.fromEntries(header.split(',').map(pair => pair.split('=')));
      const id = Number(fields.i);
      if (fields.a === 'd') {
        const mode = fields.d ?? 'a';
        if (mode === 'A') this.clear();
        if (mode === 'I') this.remove(id);
        for (const [key, image] of this.images) {
          if (mode === 'a' || (mode === 'i' && key === id)) image.rows = 0;
        }
        this.repaint();
        return true;
      }
      if (fields.a === 'p') {
        const image = this.images.get(id);
        if (image) place(image, fields);
        this.repaint();
        return true;
      }
      if (separator < 0) return true;
      const continuing = previous && !fields.a && (!fields.i || previous.id === id);
      const upload = continuing ? previous : {id, fields, chunks: [], length: 0};
      if (!continuing && (!Number.isInteger(id) || id <= 0 || id > 0xffffffff ||
          (fields.t && fields.t !== 'd') || fields.o ||
          !['T', 't', undefined].includes(fields.a))) return true;
      const chunk = data.slice(separator + 1);
      upload.length += chunk.length;
      if (upload.length > encodedBytesMax || upload.chunks.length >= 4096) return true;
      upload.chunks.push(chunk);
      if (fields.m === '1') this.pending = upload;
      else this.finish(upload);
      return true;
    }

    finish(upload) {
      let image;
      try {
        image = decode(upload);
      } catch {
        // Malformed Base64 and unsupported images must not interrupt text parsing.
        return;
      }
      if (!image) return;
      this.remove(upload.id);
      while (this.images.size >= 64 || this.pixels + image.pixels > pixelsMax ||
             this.encodedBytes + upload.length > encodedBytesMax) {
        this.remove(this.images.keys().next().value);
      }
      image.encodedBytes = upload.length;
      if (upload.fields.a === 'T') place(image, upload.fields);
      this.images.set(upload.id, image);
      this.pixels += image.pixels;
      this.encodedBytes += upload.length;
      this.decodeNext();
    }

    // Keep xterm's parser synchronous for resize. A single decode can outlive an eviction,
    // deletion, reset or dispose, so publish it only while this image still owns the ID.
    async decodeNext() {
      if (this.decoding) return;
      this.decoding = true;
      for (const [id, image] of this.images) {
        if (!image.source) continue;
        try {
          const bitmap = await createImageBitmap(image.source);
          if (this.images.get(id) === image) image.bitmap = bitmap;
          else bitmap.close();
        } catch {
          if (this.images.get(id) === image) this.remove(id);
        }
        image.source = undefined;
        this.encodedBytes -= image.encodedBytes;
        image.encodedBytes = 0;
        this.repaint();
      }
      this.decoding = false;
    }

    tile(cell, previous) {
      if (!cell) return;
      const text = cell.getChars();
      if (!text.startsWith(marker)) return;
      const low = cell.getFgColor();
      if (previous?.low !== low) previous = undefined;
      const [y, x, high] = [...text.slice(marker.length)];
      const row = y ? marks.get(y) : previous?.row ?? 0;
      const next = previous && previous.row === row ? previous.column + 1 : 0;
      const column = x ? marks.get(x) : next;
      const upper = high ? marks.get(high) : (column === next && next ? previous.upper : 0);
      const image = this.images.get(upper * 0x1000000 + low);
      if (row < image?.rows && column < image.columns) return {image, row, column, low, upper};
    }

    repaint() {
      if (this.terminal?.element) this.terminal.refresh(0, this.terminal.rows - 1);
    }

    paint(start, end) {
      if (!this.images.size) {
        this.canvas?.remove();
        this.canvas = undefined;
        return;
      }
      const { element, buffer, rows, cols, options } = this.terminal;
      const screen = element?.querySelector('.xterm-screen');
      if (!screen || !screen.clientWidth || !screen.clientHeight) return;
      if (!this.canvas) {
        this.canvas = document.createElement('canvas');
        this.canvas.className = 'kitty-images';
        this.canvas.style.cssText = 'pointer-events:none;z-index:3;width:100%;height:100%';
        screen.append(this.canvas);
      }
      const canvas = this.canvas;
      const width = screen.clientWidth, height = screen.clientHeight;
      const ratio = Math.min(devicePixelRatio, Math.sqrt(pixelsMax / (width * height)));
      if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
        canvas.width = Math.round(width * ratio);
        canvas.height = Math.round(height * ratio);
        start = 0;
        end = rows - 1;
      }
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      const cw = canvas.width / cols, ch = canvas.height / rows;
      ctx.fillStyle = options.theme?.background || '#000';
      const top = Math.round(start * ch);
      ctx.clearRect(0, top, canvas.width, Math.round((end + 1) * ch) - top);
      for (let y = start; y <= end; y++) {
        const line = buffer.active.getLine(buffer.active.viewportY + y);
        if (!line?.translateToString(true).includes(marker)) continue;
        let tile;
        for (let x = 0; x < cols; x++) {
          tile = this.tile(line.getCell(x), tile);
          if (!tile?.image.bitmap) continue;
          const {bitmap, rows, columns} = tile.image;
          const scale = Math.min(columns * cw / bitmap.width, rows * ch / bitmap.height);
          const w = bitmap.width * scale, h = bitmap.height * scale;
          const left = Math.round(x * cw), top = Math.round(y * ch);
          ctx.save();
          ctx.beginPath();
          ctx.rect(left, top, Math.round((x + 1) * cw) - left, Math.round((y + 1) * ch) - top);
          ctx.clip();
          ctx.fill();
          ctx.drawImage(bitmap, (x - tile.column) * cw + (columns * cw - w) / 2,
            (y - tile.row) * ch + (rows * ch - h) / 2, w, h);
          ctx.restore();
        }
      }
    }
  };
})();
