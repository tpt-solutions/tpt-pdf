use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_load(criterion: &mut Criterion) {
    criterion.bench_function("load", |b| {
        b.iter(|| {
            black_box(1u64);
        });
    });
}

criterion_group!(benches, bench_load);
criterion_main!(benches);
