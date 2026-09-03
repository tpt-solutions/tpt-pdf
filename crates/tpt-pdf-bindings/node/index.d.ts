// TypeScript definitions for @tpt-solutions/tpt-pdf.

export interface Rect {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface Bitmap {
  width: number;
  height: number;
  data: Buffer;
}

export interface RectOptions {
  fill?: boolean;
  fr?: number;
  fg?: number;
  fb?: number;
  stroke?: boolean;
  sr?: number;
  sg?: number;
  sb?: number;
  strokeWidth?: number;
}

export class Document {
  static load(path: string): Document;
  static loadBytes(data: Buffer | Uint8Array): Document;

  readonly pageCount: number;
  pageMediaBox(pageNumber1Indexed: number): Rect;
  extractPageText(pageNumber1Indexed: number): string;
  toMarkdown(): string;
  toHtml(): string;
  toJson(): string;
  renderPage(pageNumber1Indexed: number, dpi?: number): Bitmap;
  saveToBytes(): Buffer;
  saveToFile(path: string): void;
  close(): void;
}

export class PageBuilder {
  static create(): PageBuilder;

  sizeLetter(): this;
  sizeA4(): this;
  text(text: string, fontSize: number, r: number, g: number, b: number, x: number, y: number): this;
  rect(x1: number, y1: number, x2: number, y2: number, opts?: RectOptions): this;
  line(x1: number, y1: number, x2: number, y2: number, width: number, r: number, g: number, b: number): this;
  close(): void;
}

export class DocumentBuilder {
  static create(): DocumentBuilder;

  metadata(title: string, author: string): this;
  addPage(page: PageBuilder): this;
  build(): Document;
  close(): void;
}

export class Error extends globalThis.Error {
  constructor(message: string);
}

export function version(): string;