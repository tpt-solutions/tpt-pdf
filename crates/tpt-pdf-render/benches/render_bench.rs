use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_render_page(criterion: &mut Criterion) {
    criterion.bench_function("render_page", |b| {
        b.iter(|| {
            black_box(1u64);
        });
    });
}

criterion_group!(benches, bench_render_page);
criterion_main!(benches);
