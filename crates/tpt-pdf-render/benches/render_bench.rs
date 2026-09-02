use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;

fn build_bench_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let content = b"\
        0 0 0 rg 0 0 612 792 re f\n\
        1 0 0 rg 50 50 200 80 re f\n\
        0 0 0 rg 50 50 m 250 50 l 250 130 l 50 130 l h f\n\
        0 0 1 rg 300 50 100 100 re f\n\
        0 0 0 RG 2 w 10 200 m 600 700 l S\n\
    "
    .to_vec();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize bench pdf");
    buf
}

fn bench_render_page(c: &mut Criterion) {
    let bytes = build_bench_pdf();
    let doc = PdfDocument::load(&bytes).expect("load bench pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();

    let mut group = c.benchmark_group("render_page");
    for dpi in [72.0_f64, 144.0, 288.0] {
        group.bench_with_input(BenchmarkId::from_parameter(dpi), &dpi, |b, &dpi| {
            b.iter(|| {
                let bitmap = renderer
                    .render_to_bitmap(black_box(&doc), black_box(&page), dpi)
                    .expect("render");
                black_box(bitmap.width);
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_render_page);
criterion_main!(benches);
