//! `tpt-pdf` — command-line front end for the tpt-pdf crates.
//!
//! Exit codes:
//! - `0` success
//! - `1` usage or I/O error (bad arguments, missing file, unwritable output)
//! - `2` PDF error (malformed, encrypted without password, unsupported feature)
//! - `3` verification or compliance failed (signature, PDF/A, PDF/UA,
//!   preflight, redaction verification)

mod commands;

use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

/// Process exit status, mapped from [`CliError`].
pub const EXIT_OK: u8 = 0;
pub const EXIT_USAGE: u8 = 1;
pub const EXIT_PDF: u8 = 2;
pub const EXIT_VERIFY: u8 = 3;

/// Errors surfaced to the user as a single line on stderr.
#[derive(Debug)]
pub enum CliError {
    /// Bad arguments or I/O problems (exit 1).
    Usage(String),
    /// The PDF could not be read or processed (exit 2).
    Pdf(String),
    /// A verification or compliance check failed (exit 3).
    Verify(String),
}

impl CliError {
    fn exit_code(&self) -> u8 {
        match self {
            CliError::Usage(_) => EXIT_USAGE,
            CliError::Pdf(_) => EXIT_PDF,
            CliError::Verify(_) => EXIT_VERIFY,
        }
    }

    fn message(&self) -> &str {
        match self {
            CliError::Usage(m) | CliError::Pdf(m) | CliError::Verify(m) => m,
        }
    }
}

pub type CliResult<T> = Result<T, CliError>;

/// Map a core/generation error into a PDF-level CLI error.
pub fn pdf_err(context: &str, err: impl std::fmt::Display) -> CliError {
    CliError::Pdf(format!("{context}: {}", one_line(&err.to_string())))
}

/// Map an I/O error into a usage-level CLI error.
pub fn io_err(context: &str, err: impl std::fmt::Display) -> CliError {
    CliError::Usage(format!("{context}: {}", one_line(&err.to_string())))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Parser)]
#[command(
    name = "tpt-pdf",
    version,
    about = "Inspect, extract, render, check, sign and redact PDF files",
    long_about = "Inspect, extract, render, check, sign and redact PDF files.\n\n\
                  Exit codes: 0 ok, 1 usage/IO error, 2 PDF error, 3 verification or \
                  compliance failed.",
    propagate_version = true,
    arg_required_else_help = true
)]
struct Cli {
    /// Emit machine-readable JSON on stdout (where supported).
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show page count, version, encryption, metadata and page sizes.
    Info { file: String },
    /// Print extracted text (all pages, or one with --page).
    Text {
        file: String,
        /// 1-based page number.
        #[arg(long)]
        page: Option<usize>,
    },
    /// Detect and print tables.
    Tables {
        file: String,
        #[arg(long)]
        page: Option<usize>,
    },
    /// Export text and tables as Markdown, JSON, CSV or XLSX.
    Extract {
        file: String,
        #[arg(long, value_enum, default_value_t = ExtractFormat::Md)]
        format: ExtractFormat,
        /// Output path. Required for xlsx; stdout otherwise.
        #[arg(short, long)]
        output: Option<String>,
        #[arg(long)]
        page: Option<usize>,
        /// Do not run OCR on pages without a text layer.
        #[arg(long)]
        no_ocr: bool,
    },
    /// Render one page to a PNG file.
    Render {
        file: String,
        /// 1-based page number.
        #[arg(long, default_value_t = 1)]
        page: usize,
        #[arg(long, default_value_t = 150.0)]
        dpi: f64,
        /// Output PNG path. Defaults to `page-<N>.png` in the current directory.
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Convert a PDF to Markdown, HTML, JSON or plain text.
    Convert {
        file: String,
        #[arg(long, value_enum, default_value_t = ConvertFormat::Md)]
        to: ConvertFormat,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Concatenate PDFs into one file.
    Merge {
        /// Two or more input files, in order.
        #[arg(required = true, num_args = 2..)]
        files: Vec<String>,
        #[arg(short, long)]
        output: String,
    },
    /// Write each page of a PDF to its own file in a directory.
    Split {
        file: String,
        /// Output directory (created if missing).
        #[arg(short = 'd', long)]
        out_dir: String,
    },
    /// Digitally sign a PDF (self-signed P-256 by default).
    Sign {
        file: String,
        #[arg(short, long)]
        output: String,
        /// Common name for the self-signed certificate.
        #[arg(long, default_value = "tpt-pdf signer")]
        name: String,
        /// DER-encoded PKCS#8 P-256 private key (use with --cert).
        #[arg(long, requires = "cert")]
        key: Option<String>,
        /// DER-encoded X.509 certificate matching --key.
        #[arg(long, requires = "key")]
        cert: Option<String>,
    },
    /// Check digital signatures and report their status.
    Verify { file: String },
    /// Validate PDF/A and PDF/UA conformance.
    Compliance {
        file: String,
        /// Also validate against a PDF/A level.
        #[arg(long, value_enum)]
        pdfa: Option<PdfALevel>,
    },
    /// Preflight, compliance, structure, encryption and signature report with suggested fixes.
    Doctor {
        file: String,
        /// PDF/A level to check against (optional).
        #[arg(long, value_enum)]
        pdfa: Option<PdfALevel>,
    },
    /// Apply automatic remediations and write a new file.
    Fix {
        file: String,
        #[arg(short, long)]
        output: String,
        /// Also recompress Flate streams.
        #[arg(long)]
        recompress: bool,
    },
    /// Redact rectangles (PDF user space, origin bottom-left).
    Redact {
        file: String,
        /// Rectangle as PAGE,X1,Y1,X2,Y2. Repeatable.
        #[arg(long = "rect", required = true, value_name = "PAGE,X1,Y1,X2,Y2")]
        rects: Vec<String>,
        #[arg(short, long)]
        output: String,
        /// Re-extract text from the output and fail if text remains under a rectangle.
        #[arg(long)]
        verify: bool,
    },
    /// Run the MCP (Model Context Protocol) stdio server.
    Mcp,
    /// Print shell completion scripts.
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ExtractFormat {
    Md,
    Json,
    Csv,
    Xlsx,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ConvertFormat {
    Md,
    Html,
    Json,
    Txt,
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub enum PdfALevel {
    #[value(name = "1b")]
    A1b,
    #[value(name = "2b")]
    A2b,
    #[value(name = "3b")]
    A3b,
    #[value(name = "1a")]
    A1a,
    #[value(name = "2a")]
    A2a,
    #[value(name = "3a")]
    A3a,
}

impl From<PdfALevel> for tpt_pdf_generation::PdfAConformance {
    fn from(level: PdfALevel) -> Self {
        use tpt_pdf_generation::PdfAConformance as C;
        match level {
            PdfALevel::A1b => C::PdfA1B,
            PdfALevel::A2b => C::PdfA2B,
            PdfALevel::A3b => C::PdfA3B,
            PdfALevel::A1a => C::PdfA1A,
            PdfALevel::A2a => C::PdfA2A,
            PdfALevel::A3a => C::PdfA3A,
        }
    }
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            // --help and --version are successes; everything else is a usage error.
            let code = match err.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => {
                    EXIT_OK
                }
                _ => EXIT_USAGE,
            };
            let _ = err.print();
            return ExitCode::from(code);
        }
    };

    let json = cli.json;
    let result = match cli.command {
        Command::Mcp => commands::mcp(),
        Command::Completions { shell } => {
            let mut cmd = Cli::command();
            clap_complete::generate(shell, &mut cmd, "tpt-pdf", &mut std::io::stdout());
            Ok(())
        }
        Command::Info { file } => commands::info(&file, json),
        Command::Text { file, page } => commands::text(&file, page, json),
        Command::Tables { file, page } => commands::tables(&file, page, json),
        Command::Extract {
            file,
            format,
            output,
            page,
            no_ocr,
        } => commands::extract(&file, format, output.as_deref(), page, no_ocr),
        Command::Render {
            file,
            page,
            dpi,
            output,
        } => commands::render(&file, page, dpi, output.as_deref(), json),
        Command::Convert { file, to, output } => commands::convert(&file, to, output.as_deref()),
        Command::Merge { files, output } => commands::merge(&files, &output, json),
        Command::Split { file, out_dir } => commands::split(&file, &out_dir, json),
        Command::Sign {
            file,
            output,
            name,
            key,
            cert,
        } => commands::sign(&file, &output, &name, key.as_deref(), cert.as_deref(), json),
        Command::Verify { file } => commands::verify(&file, json),
        Command::Compliance { file, pdfa } => commands::compliance(&file, pdfa, json),
        Command::Doctor { file, pdfa } => commands::doctor(&file, pdfa, json),
        Command::Fix {
            file,
            output,
            recompress,
        } => commands::fix(&file, &output, recompress, json),
        Command::Redact {
            file,
            rects,
            output,
            verify,
        } => commands::redact(&file, &rects, &output, verify, json),
    };

    match result {
        Ok(()) => ExitCode::from(EXIT_OK),
        Err(err) => {
            eprintln!("error: {}", err.message());
            ExitCode::from(err.exit_code())
        }
    }
}
