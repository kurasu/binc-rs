//! Reading documents and their history with what is in the prelude

use binc_repo::prelude::*;

#[test]
fn earlier_states() {
    let doc = Repo::new().create();
    let trip = NewNode::new("trip").name("Lisbon").set("budget", 800u16);
    let info = TransactionInfo::new("Plan").by("Ann").at(5);
    let trip = doc.transact_with(info, |tx| tx.add(ROOT, trip)).unwrap();
    doc.add_snapshot(TransactionInfo::new("Version 1")).unwrap();
    doc.transact(|tx| {
        tx.set_name(trip, "Porto")?;
        tx.set_attribute(trip, "budget", 900u16)
    })
    .unwrap();

    let mut timeline = doc.timeline();
    let mut show = |entry: &LogEntry| {
        let view = timeline.view_of(entry)?;
        let trip = view.node(trip).unwrap();
        Some((trip.name().to_string(), trip.get("budget").unwrap()))
    };
    let (lisbon, porto) = (("Lisbon".to_string(), 800), ("Porto".to_string(), 900));
    assert_eq!(show(&doc.snapshots()[0]), Some(lisbon.clone()));
    let log = doc.log(usize::MAX);
    let states: Vec<_> = log.iter().map(|entry| show(entry).unwrap()).collect();
    assert_eq!(states, [lisbon.clone(), lisbon, porto]);

    // The server has not confirmed it yet
    let unconfirmed = LogEntry {
        range: None,
        ..log[0].clone()
    };
    assert_eq!(show(&unconfirmed), None);

    let view = doc.view();
    let budgets = view.find("trip").map(|trip| trip.get::<u32>("budget"));
    assert_eq!(budgets.collect::<Vec<_>>(), [Some(900)]);
    assert!(view.node(NodeId::new(99)).is_none());
}
