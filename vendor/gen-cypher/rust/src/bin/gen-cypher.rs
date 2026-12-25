use std::{
    env, fs,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
};

use gen_cypher::{
    BinaryFormat, DecodeFormat, FileCipher, FileOptions, GenCypher, PlaintextFormat,
    SymmetricOptions, decode_binary_text, decode_plaintext_text, encode_binary_text,
    encode_plaintext_text,
};
use zeroize::{Zeroize, Zeroizing};

const HELP: &str = concat!(
    "gen-cypher ",
    env!("CARGO_PKG_VERSION"),
    r"

Native implementation of the GenCypherSymetric v3 wire formats.

USAGE:
  gen-cypher encode [OPTIONS]
  gen-cypher decode [OPTIONS]
  gen-cypher encode-file [OPTIONS] --input FILE
  gen-cypher decode-file [OPTIONS]
  gen-cypher encode-legacy [OPTIONS] --input FILE
  gen-cypher decode-legacy [OPTIONS]

KEY OPTIONS:
  --key-file FILE          Binary master key (32 or 64 bytes)
  --key-hex HEX            Hexadecimal master key
  --subkey-file FILE       Add a binary subkey; repeat in pipeline order
  --subkey-hex HEX         Add a hexadecimal subkey; repeat in pipeline order
  --salt-hex HEX           Fixed 32-byte salt
  --pepper-hex HEX         Secret deployment pepper
  --static-aad-hex HEX     Static AAD bound when constructing the cipher

I/O OPTIONS:
  --input FILE             Read from FILE instead of stdin
  --output FILE            Write to FILE instead of stdout
  --aad-hex HEX            Per-message AAD for encode/decode
  --input-format FORMAT    encode: raw, utf8, utf16le, hex, base64 (default raw)
  --output-format FORMAT   decode: raw, utf8, utf16le, hex, base64 (default raw)
  --cipher-format FORMAT   Envelope format: raw, hex, base64 (default raw)

FILE OPTIONS:
  --chunk-size BYTES       Plaintext record size (default 2048)
  --file-aad-hex HEX       File-level AAD
  --max-output BYTES       Refuse to write more than this many bytes
  --decode-format FORMAT   decode-file: v3, legacy, auto (default v3)

Secrets supplied on the command line may be visible to other local processes;
prefer --key-file and restrict its permissions.
"
);

struct Arguments {
    command: String,
    options: Vec<(String, String)>,
}

impl Arguments {
    fn parse() -> Result<Self, String> {
        let mut values = env::args().skip(1);
        let Some(command) = values.next() else {
            return Err(HELP.to_owned());
        };
        if matches!(command.as_str(), "help" | "--help" | "-h") {
            return Ok(Self {
                command: "help".to_owned(),
                options: Vec::new(),
            });
        }
        if matches!(command.as_str(), "version" | "--version" | "-V") {
            return Ok(Self {
                command: "version".to_owned(),
                options: Vec::new(),
            });
        }

        let mut options = Vec::new();
        while let Some(name) = values.next() {
            if !name.starts_with("--") {
                return Err(format!("unexpected positional argument: {name}"));
            }
            let value = values
                .next()
                .ok_or_else(|| format!("missing value for {name}"))?;
            if value.starts_with("--") {
                return Err(format!("missing value for {name}"));
            }
            options.push((name, value));
        }
        Ok(Self { command, options })
    }

    fn one(&self, name: &str) -> Result<Option<&str>, String> {
        let mut matches = self
            .options
            .iter()
            .filter(|(candidate, _)| candidate == name)
            .map(|(_, value)| value.as_str());
        let first = matches.next();
        if matches.next().is_some() {
            return Err(format!("{name} may only be supplied once"));
        }
        Ok(first)
    }

    fn validate(&self, allowed: &[&str]) -> Result<(), String> {
        for (name, _) in &self.options {
            if !allowed.contains(&name.as_str()) {
                return Err(format!("unknown option for {}: {name}", self.command));
            }
        }
        Ok(())
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("gen-cypher: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let arguments = Arguments::parse()?;
    match arguments.command.as_str() {
        "help" => {
            print!("{HELP}");
            Ok(())
        }
        "version" => {
            println!("gen-cypher {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "encode" | "decode" => run_message(&arguments),
        "encode-file" | "decode-file" | "encode-legacy" | "decode-legacy" => run_file(&arguments),
        unknown => Err(format!("unknown command: {unknown}\n\n{HELP}")),
    }
}

const KEY_OPTIONS: &[&str] = &[
    "--key-file",
    "--key-hex",
    "--subkey-file",
    "--subkey-hex",
    "--salt-hex",
    "--pepper-hex",
    "--static-aad-hex",
];

fn run_message(arguments: &Arguments) -> Result<(), String> {
    let mut allowed = KEY_OPTIONS.to_vec();
    allowed.extend([
        "--input",
        "--output",
        "--aad-hex",
        "--input-format",
        "--output-format",
        "--cipher-format",
    ]);
    arguments.validate(&allowed)?;

    let cipher = build_cipher(arguments)?;
    let mut input = Zeroizing::new(read_all(arguments.one("--input")?)?);
    let aad = Zeroizing::new(optional_hex(arguments.one("--aad-hex")?)?);
    let cipher_format = parse_binary_format(arguments.one("--cipher-format")?.unwrap_or("raw"))?;

    let output = if arguments.command == "encode" {
        let input_format = arguments.one("--input-format")?.unwrap_or("raw");
        let plaintext = if input_format == "raw" {
            Zeroizing::new(std::mem::take(&mut *input))
        } else {
            let text = std::str::from_utf8(&input)
                .map_err(|_| "textual input must be valid UTF-8".to_owned())?;
            Zeroizing::new(
                decode_plaintext_text(text, parse_plaintext_format(input_format)?)
                    .map_err(|error| error.to_string())?,
            )
        };
        let envelope = cipher
            .encode(&plaintext, aad.as_deref())
            .map_err(|error| error.to_string())?;
        if let Some(format) = cipher_format {
            Zeroizing::new(encode_binary_text(&envelope, format).into_bytes())
        } else {
            Zeroizing::new(envelope)
        }
    } else {
        let mut envelope = if let Some(format) = cipher_format {
            let text = std::str::from_utf8(&input)
                .map_err(|_| "textual ciphertext must be valid UTF-8".to_owned())?;
            decode_binary_text(text, format).map_err(|error| error.to_string())?
        } else {
            std::mem::take(&mut *input)
        };
        let plaintext = Zeroizing::new(
            cipher
                .decode(&envelope, aad.as_deref())
                .map_err(|error| error.to_string())?,
        );
        envelope.zeroize();
        let output_format = arguments.one("--output-format")?.unwrap_or("raw");
        if output_format == "raw" {
            plaintext
        } else {
            Zeroizing::new(
                encode_plaintext_text(&plaintext, parse_plaintext_format(output_format)?)
                    .into_bytes(),
            )
        }
    };

    write_all(arguments.one("--output")?, &output)
}

fn run_file(arguments: &Arguments) -> Result<(), String> {
    let mut allowed = KEY_OPTIONS.to_vec();
    allowed.extend([
        "--input",
        "--output",
        "--chunk-size",
        "--file-aad-hex",
        "--max-output",
        "--decode-format",
    ]);
    arguments.validate(&allowed)?;

    let cipher = build_cipher(arguments)?;
    let file_cipher = FileCipher::new(&cipher);
    let file_aad = Zeroizing::new(optional_hex(arguments.one("--file-aad-hex")?)?);
    let chunk_size = parse_usize(arguments.one("--chunk-size")?, 2 * 1024, "--chunk-size")?;
    let max_output_bytes = parse_u64(arguments.one("--max-output")?, u64::MAX, "--max-output")?;
    let decode_format = match arguments.one("--decode-format")?.unwrap_or("v3") {
        "v3" => DecodeFormat::V3,
        "legacy" | "legacy-v1" => DecodeFormat::LegacyV1,
        "auto" => DecodeFormat::Auto,
        other => return Err(format!("unsupported decode format: {other}")),
    };
    let options = FileOptions {
        chunk_size,
        aad: file_aad.as_deref(),
        max_output_bytes,
        decode_format,
    };

    let input_path = arguments.one("--input")?.map(PathBuf::from);
    let output_path = arguments.one("--output")?.map(PathBuf::from);
    if arguments.command.starts_with("encode") && input_path.is_none() {
        return Err("file encoding requires --input so its length is known".to_owned());
    }
    reject_same_file(input_path.as_deref(), output_path.as_deref())?;
    let plaintext_length = input_path
        .as_ref()
        .map(fs::metadata)
        .transpose()
        .map_err(|error| error.to_string())?
        .map_or(0, |metadata| metadata.len());
    let mut input = open_reader(input_path.as_deref())?;
    let mut output = open_writer(output_path.as_deref())?;

    let stats = match arguments.command.as_str() {
        "encode-file" => file_cipher.encode_v3(&mut input, &mut output, plaintext_length, options),
        "decode-file" => file_cipher.decode(&mut input, &mut output, options),
        "encode-legacy" => {
            file_cipher.encode_legacy_v1(&mut input, &mut output, plaintext_length, options)
        }
        "decode-legacy" => file_cipher.decode_legacy_v1(&mut input, &mut output, options),
        _ => unreachable!(),
    }
    .map_err(|error| error.to_string())?;
    output.flush().map_err(|error| error.to_string())?;
    eprintln!(
        "{} record(s), {} input byte(s), {} output byte(s), format v{}",
        stats.records, stats.input_bytes, stats.output_bytes, stats.file_format_version
    );
    Ok(())
}

fn build_cipher(arguments: &Arguments) -> Result<GenCypher, String> {
    let master = Zeroizing::new(required_key(arguments, "--key-file", "--key-hex")?);
    let mut subkeys = Zeroizing::new(Vec::new());
    for (name, value) in &arguments.options {
        match name.as_str() {
            "--subkey-file" => subkeys.push(read_key_file(value)?),
            "--subkey-hex" => subkeys.push(parse_hex(value)?),
            _ => {}
        }
    }
    let salt = optional_hex(arguments.one("--salt-hex")?)?;
    let pepper = Zeroizing::new(optional_hex(arguments.one("--pepper-hex")?)?);
    let aad_static = Zeroizing::new(optional_hex(arguments.one("--static-aad-hex")?)?);
    let subkey_refs = subkeys.iter().map(Vec::as_slice).collect::<Vec<_>>();
    GenCypher::new(
        &master,
        &subkey_refs,
        SymmetricOptions {
            salt: salt.as_deref(),
            pepper: pepper.as_deref(),
            aad_static: aad_static.as_deref(),
        },
    )
    .map_err(|error| error.to_string())
}

fn required_key(arguments: &Arguments, file_name: &str, hex_name: &str) -> Result<Vec<u8>, String> {
    match (arguments.one(file_name)?, arguments.one(hex_name)?) {
        (Some(_), Some(_)) => Err(format!("supply exactly one of {file_name} or {hex_name}")),
        (Some(path), None) => read_key_file(path),
        (None, Some(value)) => parse_hex(value),
        (None, None) => Err(format!("missing {file_name} or {hex_name}")),
    }
}

fn read_key_file(path: &str) -> Result<Vec<u8>, String> {
    let mut reader = fs::File::open(path)
        .map_err(|error| error.to_string())?
        .take(GenCypher::KEY_MAX_LEN as u64 + 1);
    let mut key = Vec::with_capacity(GenCypher::KEY_MAX_LEN);
    reader
        .read_to_end(&mut key)
        .map_err(|error| error.to_string())?;
    if key.len() > GenCypher::KEY_MAX_LEN {
        key.zeroize();
        return Err(format!(
            "key file exceeds {} bytes: {path}",
            GenCypher::KEY_MAX_LEN
        ));
    }
    Ok(key)
}

fn optional_hex(value: Option<&str>) -> Result<Option<Vec<u8>>, String> {
    value.map(parse_hex).transpose()
}

fn parse_hex(value: &str) -> Result<Vec<u8>, String> {
    let compact = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    if compact.len() % 2 != 0 {
        return Err("hexadecimal values must contain an even number of digits".to_owned());
    }
    hex::decode(compact).map_err(|_| "invalid hexadecimal value".to_owned())
}

fn parse_plaintext_format(value: &str) -> Result<PlaintextFormat, String> {
    match value {
        "utf8" | "utf-8" => Ok(PlaintextFormat::Utf8),
        "utf16le" | "utf-16le" => Ok(PlaintextFormat::Utf16Le),
        "hex" => Ok(PlaintextFormat::Hex),
        "base64" => Ok(PlaintextFormat::Base64),
        other => Err(format!("unsupported plaintext format: {other}")),
    }
}

fn parse_binary_format(value: &str) -> Result<Option<BinaryFormat>, String> {
    match value {
        "raw" => Ok(None),
        "hex" => Ok(Some(BinaryFormat::Hex)),
        "base64" => Ok(Some(BinaryFormat::Base64)),
        other => Err(format!("unsupported cipher format: {other}")),
    }
}

fn parse_usize(value: Option<&str>, default: usize, name: &str) -> Result<usize, String> {
    value.map_or(Ok(default), |raw| {
        raw.parse::<usize>()
            .map_err(|_| format!("invalid integer for {name}: {raw}"))
    })
}

fn parse_u64(value: Option<&str>, default: u64, name: &str) -> Result<u64, String> {
    value.map_or(Ok(default), |raw| {
        raw.parse::<u64>()
            .map_err(|_| format!("invalid integer for {name}: {raw}"))
    })
}

fn read_all(path: Option<&str>) -> Result<Vec<u8>, String> {
    let reader = open_reader(path.map(PathBuf::from).as_deref())?;
    let maximum = GenCypher::MAX_INPUT_LEN
        .checked_mul(2)
        .and_then(|value| value.checked_add(4096))
        .ok_or_else(|| "input limit overflow".to_owned())?;
    let take_limit =
        u64::try_from(maximum).map_err(|_| "input limit exceeds platform capacity".to_owned())? + 1;
    let mut reader = reader.take(take_limit);
    let mut output = Vec::new();
    reader
        .read_to_end(&mut output)
        .map_err(|error| error.to_string())?;
    if output.len() > maximum {
        output.zeroize();
        return Err("input exceeds the maximum encoded envelope size".to_owned());
    }
    Ok(output)
}

fn reject_same_file(
    input: Option<&std::path::Path>,
    output: Option<&std::path::Path>,
) -> Result<(), String> {
    let (Some(input), Some(output)) = (input, output) else {
        return Ok(());
    };
    let same_spelling = input == output;
    let same_existing_file = fs::canonicalize(input)
        .and_then(|left| fs::canonicalize(output).map(|right| left == right))
        .unwrap_or(false);
    if same_spelling || same_existing_file {
        return Err("input and output paths must identify different files".to_owned());
    }
    Ok(())
}

fn write_all(path: Option<&str>, bytes: &[u8]) -> Result<(), String> {
    let mut writer = open_writer(path.map(PathBuf::from).as_deref())?;
    writer.write_all(bytes).map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())
}

fn open_reader(path: Option<&std::path::Path>) -> Result<Box<dyn Read>, String> {
    path.map_or_else(
        || Ok(Box::new(io::stdin()) as Box<dyn Read>),
        |value| {
            fs::File::open(value)
                .map(|file| Box::new(file) as Box<dyn Read>)
                .map_err(|error| error.to_string())
        },
    )
}

fn open_writer(path: Option<&std::path::Path>) -> Result<Box<dyn Write>, String> {
    path.map_or_else(
        || Ok(Box::new(io::stdout()) as Box<dyn Write>),
        |value| {
            fs::File::create(value)
                .map(|file| Box::new(file) as Box<dyn Write>)
                .map_err(|error| error.to_string())
        },
    )
}
