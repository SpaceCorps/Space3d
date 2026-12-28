//! A server that falls behind must cost an honest player nothing but the pause itself, and one
//! whose ticks come in bursts (a room driven by frame time) must lose nothing to them.

mod bounds;
mod clock;
mod frames;
mod game;
mod honest;
