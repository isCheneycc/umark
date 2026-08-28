pub mod app_model;
mod assets;
mod bootstrap;
mod persistence;
mod termination;
mod update;
mod window;

fn main() {
    bootstrap::run();
}
