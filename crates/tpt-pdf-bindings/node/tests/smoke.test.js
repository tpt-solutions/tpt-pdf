'use strict';

// Node test suite for @tpt-solutions/tpt-pdf. Run with:
//   npm install
//   npm test
//
// These tests require the C ABI library to be built first:
//   cargo build -p tpt-pdf-capi --release

const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const tpt = require('..');

test('version returns a non-empty string', () => {
  const v = tpt.version();
  assert.ok(typeof v === 'string' && v.length > 0, `version was ${v!}`);
});

test('build, save, reload, extract, render', () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'tpt-pdf-node-'));
  try {
    const outPath = path.join(tmpDir, 'out.pdf');

    const doc = tpt.DocumentBuilder.create()
      .metadata('NodeSmoke', 'tpt-pdf')
      .addPage(
        tpt.PageBuilder.create()
          .sizeA4()
          .text('Hello from Node!', 12.0, 0, 0, 0, 50, 750)
          .rect(50, 700, 200, 720, { fill: true, fr: 1, fg: 0.5, fb: 0 })
          .line(50, 750, 200, 750, 1.5, 0, 0, 1),
      )
      .build();
    assert.strictEqual(doc.pageCount, 1);
    doc.saveToFile(outPath);

    const reloaded = tpt.Document.load(outPath);
    assert.strictEqual(reloaded.pageCount, 1);
    const box = reloaded.pageMediaBox(1);
    assert.ok(box.x2 - box.x1 > 0);
    assert.ok(box.y2 - box.y1 > 0);

    const text = reloaded.extractPageText(1);
    assert.strictEqual(typeof text, 'string');

    const md = reloaded.toMarkdown();
    assert.ok(typeof md === 'string' && md.length > 0);

    const html = reloaded.toHtml();
    assert.ok(html.includes('<'));

    const buf = reloaded.saveToBytes();
    assert.ok(buf.length > 5);
    assert.strictEqual(buf.subarray(0, 5).toString('utf-8'), '%PDF-');

    const bmp = reloaded.renderPage(1, 72);
    assert.ok(bmp.width > 0);
    assert.ok(bmp.height > 0);
    assert.ok(bmp.data.length > 0);

    doc.close();
    reloaded.close();
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('loadBytes round-trips an in-memory document', () => {
  const doc = tpt.DocumentBuilder.create()
    .addPage(tpt.PageBuilder.create().sizeA4().text('Bytes', 12.0, 0, 0, 0, 50, 750))
    .build();
  const bytes = doc.saveToBytes();
  doc.close();

  const reloaded = tpt.Document.loadBytes(bytes);
  assert.strictEqual(reloaded.pageCount, 1);
  reloaded.close();
});