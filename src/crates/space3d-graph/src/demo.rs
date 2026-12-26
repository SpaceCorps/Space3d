//! Ready-made graphs used by `src/examples/graph_demo`, the editor story and the tests: a door
//! that opens when something enters its trigger, a coin that reports itself when collected,
//! and a score counter.

use crate::graph::{Comment, Graph};
use crate::value::Value;

fn s(v: &str) -> Value {
    Value::String(v.into())
}

/// Door trigger: runs on a trigger (sensor) entity and moves the entity named `door`. The
/// door slides up by `lift` while open; it opens on trigger enter (plays `door`, sends
/// `door_opened`) and closes `close_after` ticks after the trigger is left.
pub fn door_graph(door: &str, lift: f32, close_after: i64) -> Graph {
    let mut g = Graph::new("Door");
    let find = g.node("entity.find", [500.0, 110.0], &[("name", s(door))]);
    g.set_variable("open", Value::Bool(false));
    g.set_variable("closed_at", Value::Vec3([0.0; 3]));

    // Remember where the door starts.
    let start = g.add_node("event.start", [20.0, 20.0]);
    let get_t = g.add_node("transform.get", [20.0, 110.0]);
    let set_home = g.node("var.set", [260.0, 20.0], &[("name", s("closed_at"))]);
    g.link(start, "then", set_home, "in");
    g.link(get_t, "position", set_home, "value");
    g.link(find, "entity", get_t, "entity");

    // Open on enter.
    let enter = g.add_node("event.trigger_enter", [20.0, 260.0]);
    let set_open = g.node(
        "var.set",
        [260.0, 260.0],
        &[("name", s("open")), ("value", Value::Bool(true))],
    );
    let sound = g.node("audio.play", [500.0, 260.0], &[("sound", s("door"))]);
    let send = g.node("event.send", [740.0, 260.0], &[("name", s("door_opened"))]);
    g.link(enter, "then", set_open, "in");
    g.link(set_open, "then", sound, "in");
    g.link(sound, "then", send, "in");
    g.link(enter, "other", send, "payload");

    // Close a while after leaving.
    let exit = g.add_node("event.trigger_exit", [20.0, 430.0]);
    let delay = g.node("flow.delay", [260.0, 430.0], &[("ticks", Value::Int(close_after))]);
    let set_closed = g.node(
        "var.set",
        [500.0, 430.0],
        &[("name", s("open")), ("value", Value::Bool(false))],
    );
    g.link(exit, "then", delay, "in");
    g.link(delay, "then", set_closed, "in");

    // Every tick: move toward the open or the closed position.
    let tick = g.add_node("event.tick", [20.0, 580.0]);
    let open = g.node("var.get", [20.0, 680.0], &[("name", s("open"))]);
    let home = g.node("var.get", [20.0, 770.0], &[("name", s("closed_at"))]);
    let up = g.node("vec3.add", [260.0, 770.0], &[("b", Value::Vec3([0.0, lift, 0.0]))]);
    let select = g.add_node("logic.select", [500.0, 680.0]);
    let mv = g.node(
        "transform.move_towards",
        [740.0, 580.0],
        &[("step", Value::Float(0.06))],
    );
    g.link(tick, "then", mv, "in");
    g.link(open, "value", select, "condition");
    g.link(home, "value", up, "a");
    g.link(up, "result", select, "if true");
    g.link(home, "value", select, "if false");
    g.link(select, "result", mv, "target");
    g.link(find, "entity", mv, "entity");

    g.comments.push(Comment {
        text: "Open when something enters the trigger".into(),
        pos: [0.0, 215.0],
        size: [990.0, 150.0],
        color: [120, 60, 60],
    });
    g.comments.push(Comment {
        text: "Slide toward the open / closed position".into(),
        pos: [0.0, 535.0],
        size: [990.0, 330.0],
        color: [50, 90, 130],
    });
    g
}

/// Coin: on trigger enter, sends `coin` with `value` and despawns itself.
pub fn coin_graph(value: i64) -> Graph {
    let mut g = Graph::new("Coin");
    let enter = g.add_node("event.trigger_enter", [20.0, 20.0]);
    let send = g.node(
        "event.send",
        [260.0, 20.0],
        &[("name", s("coin")), ("payload", Value::Int(value))],
    );
    let sound = g.node("audio.play", [500.0, 20.0], &[("sound", s("coin"))]);
    let gone = g.add_node("entity.despawn", [740.0, 20.0]);
    g.link(enter, "then", send, "in");
    g.link(send, "then", sound, "in");
    g.link(sound, "then", gone, "in");
    g
}

/// Score counter: adds the payload of every `coin` event and 10 per `door_opened`, logging
/// the new score.
pub fn score_graph() -> Graph {
    let mut g = Graph::new("Score");
    g.set_variable("score", Value::Int(0));
    let start = g.add_node("event.start", [20.0, 20.0]);
    let hello = g.node(
        "util.log",
        [260.0, 20.0],
        &[("message", s("Collect the coins, open the door"))],
    );
    g.link(start, "then", hello, "in");

    let coin = g.node("event.custom", [20.0, 130.0], &[("name", s("coin"))]);
    let add = g.node("var.add", [260.0, 130.0], &[("name", s("score"))]);
    let text = g.node("util.concat", [500.0, 230.0], &[("a", s("Score: "))]);
    let log = g.add_node("util.log", [740.0, 130.0]);
    g.link(coin, "then", add, "in");
    g.link(coin, "payload", add, "amount");
    g.link(add, "then", log, "in");
    g.link(add, "value", text, "b");
    g.link(text, "result", log, "message");

    let door = g.node("event.custom", [20.0, 340.0], &[("name", s("door_opened"))]);
    let bonus = g.node(
        "var.add",
        [260.0, 340.0],
        &[("name", s("score")), ("amount", Value::Int(10))],
    );
    let text2 = g.node("util.concat", [500.0, 440.0], &[("a", s("Door bonus! Score: "))]);
    let log2 = g.add_node("util.log", [740.0, 340.0]);
    g.link(door, "then", bonus, "in");
    g.link(bonus, "then", log2, "in");
    g.link(bonus, "value", text2, "b");
    g.link(text2, "result", log2, "message");
    g
}
