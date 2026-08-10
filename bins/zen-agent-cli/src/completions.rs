use crate::{Cli, CompletionShell};
use clap::CommandFactory;
use clap_complete::{Generator, Shell};
use std::io::{self, Write};

pub(crate) fn write_completions(shell: CompletionShell, writer: &mut dyn Write) -> io::Result<()> {
    let source = Cli::command();
    let visible_args = source
        .get_arguments()
        .filter(|argument| !argument.is_hide_set())
        .cloned()
        .collect::<Vec<_>>();
    let visible_subcommands = source
        .get_subcommands()
        .filter(|subcommand| !subcommand.is_hide_set())
        .cloned()
        .collect::<Vec<_>>();
    let mut command = clap::Command::new("zen")
        .args(visible_args)
        .subcommands(visible_subcommands);
    command.set_bin_name("zen");
    command.build();

    let generator = match shell {
        CompletionShell::Bash => Shell::Bash,
        CompletionShell::Zsh => Shell::Zsh,
        CompletionShell::Fish => Shell::Fish,
        CompletionShell::PowerShell => Shell::PowerShell,
    };
    generator.try_generate(&command, writer)
}
#[cfg(test)]
mod tests {
    use super::write_completions;
    use crate::CompletionShell;
    use std::io::{self, Write};

    #[test]
    fn writes_each_supported_shell_to_memory() {
        for shell in [
            CompletionShell::Bash,
            CompletionShell::Zsh,
            CompletionShell::Fish,
            CompletionShell::PowerShell,
        ] {
            let mut output = Vec::new();
            write_completions(shell, &mut output).expect("generate completions");
            let script = String::from_utf8(output).expect("completion output must be UTF-8");
            assert!(!script.trim().is_empty());
            assert!(script.contains("zen"));
            assert!(script.contains("doctor"));
            assert!(script.contains("completions"));
        }
    }

    struct BrokenWriter;

    impl Write for BrokenWriter {
        fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn propagates_writer_failures() {
        let error = write_completions(CompletionShell::Bash, &mut BrokenWriter)
            .expect_err("broken writer must fail");
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
