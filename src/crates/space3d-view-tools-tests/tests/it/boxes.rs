use space3d_box_select::Marquee;
use space3d_core::glam::Vec2;

fn at(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn square(x: f32, y: f32, half: f32) -> [Vec2; 4] {
    [
        at(x - half, y - half),
        at(x + half, y + half),
        at(x + half, y - half),
        at(x - half, y + half),
    ]
}

#[test]
fn a_part_of_a_thing_is_enough_whichever_way_the_box_was_drawn() {
    for (a, b) in [(at(0.0, 0.0), at(100.0, 80.0)), (at(100.0, 0.0), at(0.0, 80.0))] {
        let marquee = Marquee::new(a, b);
        assert!(marquee.takes(&square(50.0, 40.0, 5.0)), "all of it");
        assert!(marquee.takes(&square(104.0, 40.0, 5.0)), "a side of it");
        assert!(marquee.takes(&square(104.0, 84.0, 5.0)), "a corner of it");
        assert!(!marquee.takes(&square(110.0, 40.0, 5.0)));
        assert!(!marquee.takes(&square(50.0, 90.0, 5.0)));
    }
}

#[test]
fn a_thing_that_goes_through_the_box_is_taken_and_one_that_passes_a_corner_is_not() {
    let marquee = Marquee::new(at(0.0, 0.0), at(10.0, 10.0));
    let beam = [at(-50.0, 4.0), at(50.0, 4.0), at(50.0, 6.0), at(-50.0, 6.0)];
    assert!(marquee.takes(&beam), "no corner of either is in the other");
    // Its box covers the marquee, it does not.
    let slanted = [at(-20.0, 16.0), at(16.0, -20.0), at(17.0, -19.0), at(-19.0, 17.0)];
    assert!(!marquee.takes(&slanted));
}

#[test]
fn the_floor_behind_the_box_is_left_out() {
    let floor = square(0.0, 0.0, 1000.0);
    assert!(!Marquee::new(at(-10.0, -10.0), at(10.0, 10.0)).takes(&floor));
    assert!(
        Marquee::new(at(900.0, 0.0), at(1100.0, 10.0)).takes(&floor),
        "over its edge"
    );
}

#[test]
fn points_from_nowhere_and_single_ones() {
    let marquee = Marquee::new(at(0.0, 0.0), at(10.0, 10.0));
    assert!(!marquee.takes(&[]));
    assert!(!marquee.takes(&[Vec2::NAN, at(f32::INFINITY, 0.0)]));
    assert!(marquee.takes(&[at(5.0, 5.0), Vec2::NAN]));
    assert!(marquee.takes(&[at(-5.0, 5.0), at(15.0, 5.0)]), "a line");
    assert!(!marquee.takes(&[at(-5.0, 11.0), at(15.0, 11.0)]));
}
