//! The tour shows the same as those of the libraries for other languages

use std::process::Command;

#[test]
fn the_tour_shows_what_it_should() {
    let folder = std::env::temp_dir().join(format!("binc-tour-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let run = Command::new(env!("CARGO"))
        .args(["run", "-q", "-p", "binc-repo", "--example", "tour", "--"])
        .arg(folder.join("tour.binc"))
        .output()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let text = String::from_utf8(run.stdout).unwrap();
    assert_eq!(text, include_str!("../examples/tour.txt"));
}
