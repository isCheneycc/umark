pub mod app_model;
mod bootstrap;
mod persistence;
mod termination;
mod window;

fn main() {
    bootstrap::run();
}
