use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_generate_pdf(criterion: &mut Criterion) {
    criterion.bench_function("generate_pdf", |b| {
        b.iter(|| {
            black_box(1u64);
        });
    });
}

criterion_group!(benches, bench_generate_pdf);
criterion_main!(benches);
