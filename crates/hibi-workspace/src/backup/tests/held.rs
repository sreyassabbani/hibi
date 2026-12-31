//! A run that would delete much of a workspace waits for a person.

use std::fs;

use super::super::{End, Gone, Request, StatusResult, Summary, Trigger};
use super::{World, back_up};

fn with_notes(count: usize) -> World {
    let world = World::new();
    for i in 0..count {
        world.write(&format!("notes/{i}.md"), &format!("note {i}\nof several\n"));
    }
    assert_eq!(world.run().end, End::Pushed);
    world
}

fn delete(world: &World, range: std::ops::Range<usize>) {
    for i in range {
        fs::remove_file(world.mac.join(format!("notes/{i}.md"))).unwrap();
    }
}

fn gone(world: &World) -> Option<Gone> {
    match world.engine().summary(&Default::default()) {
        Summary::Repository(overview) => overview.gone,
        other => panic!("{other:?}"),
    }
}

fn confirmed(world: &World, allow_gone: usize) -> End {
    let request = Request {
        allow_gone,
        ..Request::default()
    };
    back_up(&world.engine(), &request).end
}

#[test]
fn a_mass_deletion_commits_nothing_until_it_is_agreed_to() {
    let world = with_notes(40);
    delete(&world, 0..25);
    let head = world.head();
    let index = world.index();
    assert_eq!(
        gone(&world),
        Some(Gone {
            count: 25,
            notes: true
        })
    );
    // As the schedule would, and as "Back up now" would without asking.
    let status = world.mac.join(".git").join("hibi-backup.json");
    fs::remove_file(&status).unwrap();
    let request = Request {
        trigger: Trigger::Scheduled,
        ..Request::default()
    };
    assert_eq!(back_up(&world.engine(), &request).end, End::Held(25));
    let status = world.engine().status().unwrap();
    assert_eq!(status.result, Some(StatusResult::Failed));
    assert_eq!(status.reason.as_deref(), Some("held"));
    assert!(
        status.message.starts_with("25 files are gone"),
        "{status:?}"
    );
    assert_eq!(world.run().end, End::Held(25));
    assert_eq!((world.head(), world.index()), (head.clone(), index));
    // Agreeing to fewer than are now gone is not agreeing to these.
    assert_eq!(confirmed(&world, 24), End::Held(25));
    assert_eq!(world.head(), head);
    assert_eq!(confirmed(&world, 25), End::Pushed);
    assert_eq!(world.files_at("HEAD").len(), 16);
    assert_eq!(gone(&world), None);
    world.assert_tidy();
}

#[test]
fn a_few_deletions_or_a_small_part_of_the_folder_go_through() {
    // More than a quarter, but only twenty.
    let world = with_notes(30);
    delete(&world, 0..20);
    assert_eq!(gone(&world), None);
    assert_eq!(world.run().end, End::Pushed);
    // More than twenty, but a tenth of the folder.
    let world = with_notes(250);
    delete(&world, 0..25);
    assert_eq!(gone(&world), None);
    assert_eq!(world.run().end, End::Pushed);
}

#[test]
fn moving_a_folder_is_not_deleting_it() {
    let world = with_notes(40);
    fs::rename(world.mac.join("notes"), world.mac.join("archive")).unwrap();
    // One was edited on the way, as a link update does.
    fs::write(world.mac.join("archive/3.md"), "note 3\nof several\nmore\n").unwrap();
    assert_eq!(gone(&world), None);
    assert_eq!(world.run().end, End::Pushed);
    assert!(world.files_at("HEAD").contains(&"archive/3.md".to_owned()));
}

#[test]
fn deletions_someone_staged_are_held_too_and_only_the_folders_files_count() {
    let world = with_notes(30);
    world.git(&["rm", "-q", "-r", "notes"]);
    assert_eq!(world.run().end, End::Held(30));

    // A workspace inside a larger repository is judged by its own files.
    let world = World::new();
    for i in 0..200 {
        world.write(&format!("other/{i}.txt"), &format!("{i}\n"));
    }
    for i in 0..30 {
        world.write(&format!("vault/{i}.png"), &format!("picture {i}\n"));
    }
    assert_eq!(world.run().end, End::Pushed);
    for i in 0..25 {
        fs::remove_file(world.mac.join(format!("vault/{i}.png"))).unwrap();
    }
    let engine = world.engine_in(&world.mac.join("vault"));
    match engine.summary(&Default::default()) {
        Summary::Repository(overview) => assert_eq!(
            overview.gone,
            Some(Gone {
                count: 25,
                notes: false
            })
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(back_up(&engine, &Request::default()).end, End::Held(25));
}
