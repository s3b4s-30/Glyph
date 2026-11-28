#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    match glyph_lib::ejecutar() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error fatal al iniciar Glyph: {error}");
            ExitCode::FAILURE
        }
    }
}
