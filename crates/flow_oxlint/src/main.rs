// @lint-ignore-every LICENSELINT
use std::io::BufWriter;

use flow_oxlint::cli::CliRunResult;
use flow_oxlint::cli::CliRunner;
use flow_oxlint::cli::init_tracing;
use flow_oxlint::cli::lint_command;

fn main() -> CliRunResult {
    let command = lint_command().run();

    init_tracing();
    command.handle_threads();

    // stdio is blocked by LineWriter, use a BufWriter to reduce syscalls.
    // See `https://github.com/rust-lang/rust/issues/60673`.
    let mut stdout = BufWriter::new(std::io::stdout());
    let mut stderr = BufWriter::new(std::io::stderr());

    CliRunner::new(command, None).run(&mut stdout, &mut stderr)
}
