use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_viewer_init(criterion: &mut Criterion) {
    criterion.bench_function("viewer_init", |b| {
        b.iter(|| {
            black_box(1u64);
        });
    });
}

criterion_group!(benches, bench_viewer_init);
criterion_main!(benches);
