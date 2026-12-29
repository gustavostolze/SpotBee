use std::io::{self, IsTerminal, Write};
use std::path::Path;

use anyhow::{Context, Result};
use spotibee_core::{LibraryService, ScanOptions};

use crate::format::truncate_chars;

pub fn run(library: &mut LibraryService, path: &Path, prune: bool) -> Result<()> {
    let is_tty = io::stdout().is_terminal();

    let report = library
        .scan_directory(path, ScanOptions { prune }, |progress| {
            if is_tty && (progress.scanned_files == 1 || progress.scanned_files % 10 == 0) {
                let display = progress.current_path.display().to_string();
                let _ = write!(
                    io::stdout(),
                    "\rEscaneando ({})... {:<60}",
                    progress.scanned_files,
                    truncate_chars(&display, 60)
                );
                let _ = io::stdout().flush();
            }
        })
        .with_context(|| format!("falha ao escanear '{}'", path.display()))?;

    if is_tty {
        println!("\r{}", " ".repeat(90));
        print!("\r");
    }

    println!(
        "Varredura concluída em {:.2}s:",
        report.elapsed.as_secs_f64()
    );
    println!("  Arquivos analisados : {}", report.scanned_files);
    println!("  Adicionados         : {}", report.added);
    println!("  Atualizados         : {}", report.updated);
    println!("  Movidos/renomeados  : {}", report.moved);
    println!("  Inalterados         : {}", report.unchanged);
    if prune {
        println!("  Removidos (--prune) : {}", report.pruned);
    } else {
        println!("  Marcados ausentes   : {}", report.missing);
    }
    if report.failed > 0 {
        println!("  Erros de leitura    : {}", report.failed);
        println!("Varredura incompleta. Nenhuma faixa foi marcada como ausente ou removida.");
    }

    Ok(())
}
