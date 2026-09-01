use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_extract_text(criterion: &mut Criterion) {
    criterion.bench_function("extract_text", |b| {
        b.iter(|| {
            black_box(1u64);
        });
    });
}

criterion_group!(benches, bench_extract_text);
criterion_main!(benches);
