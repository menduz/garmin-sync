//! Dumps the messages of a FIT file: kind, then the fields.
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let mut file = std::fs::File::open(path).unwrap();
    let records = fitparser::from_reader(&mut file).unwrap();
    let mut seen = std::collections::BTreeMap::new();
    for record in &records {
        let kind = record.kind().to_string();
        let entry = seen
            .entry(kind)
            .or_insert((0usize, std::collections::BTreeSet::new()));
        entry.0 += 1;
        for field in record.fields() {
            entry
                .1
                .insert(format!("{}:{}", field.name(), field.units()));
        }
    }
    for (kind, (count, fields)) in seen {
        println!(
            "{kind} x{count}: {}",
            fields.into_iter().collect::<Vec<_>>().join(" ")
        );
    }
    // The first two monitoring messages, whole.
    for record in records
        .iter()
        .filter(|r| r.kind().to_string() == "monitoring")
        .take(3)
    {
        println!(
            "-- {:?}",
            record
                .fields()
                .iter()
                .map(|f| format!("{}={}", f.name(), f.value()))
                .collect::<Vec<_>>()
        );
    }
}
