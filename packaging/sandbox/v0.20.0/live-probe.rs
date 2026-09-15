use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::process::{self, Command};
use std::time::Duration;

fn main() {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    let result = match arguments.first().map(String::as_str) {
        Some("success") => Ok(()),
        Some("read") => fs::read(arguments.get(1).expect("path")).map(|bytes| {
            io::stdout().write_all(&bytes).expect("stdout");
        }),
        Some("write") => fs::write(arguments.get(1).expect("path"), b"probe"),
        Some("write-bytes") => {
            let count = arguments
                .get(2)
                .expect("bytes")
                .parse::<usize>()
                .expect("count");
            fs::write(arguments.get(1).expect("path"), vec![b'x'; count])
        }
        Some("output") => {
            let count = arguments
                .get(1)
                .expect("bytes")
                .parse::<usize>()
                .expect("count");
            io::stdout().write_all(&vec![b'x'; count])
        }
        Some("files") => (|| -> io::Result<()> {
            let root = arguments.get(1).expect("directory");
            let count = arguments
                .get(2)
                .expect("count")
                .parse::<usize>()
                .expect("count");
            for index in 0..count {
                fs::write(format!("{root}/{index}"), b"x")?;
            }
            Ok(())
        })(),
        Some("sleep") => {
            std::thread::sleep(Duration::from_secs(300));
            Ok(())
        }
        Some("memory") => {
            let count = arguments
                .get(1)
                .expect("bytes")
                .parse::<usize>()
                .expect("count");
            let mut bytes = vec![0_u8; count];
            for offset in (0..count).step_by(4096) {
                bytes[offset] = 1;
            }
            io::stdout().write_all(&[bytes.iter().fold(0_u8, |sum, value| sum ^ value)])
        }
        Some("tcp4") => TcpStream::connect_timeout(
            &SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                arguments.get(1).expect("port").parse().expect("port"),
            )),
            Duration::from_secs(2),
        )
        .map(|_| ()),
        Some("tcp6") => TcpStream::connect_timeout(
            &SocketAddr::from((
                Ipv6Addr::LOCALHOST,
                arguments.get(1).expect("port").parse().expect("port"),
            )),
            Duration::from_secs(2),
        )
        .map(|_| ()),
        Some("tcp") => TcpStream::connect((
            arguments.get(1).expect("host").as_str(),
            arguments.get(2).expect("port").parse().expect("port"),
        ))
        .and_then(|mut stream| {
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut reply = [0_u8; 2];
            stream.read_exact(&mut reply)
        }),
        Some("tcp6-host") => format!(
            "{}:{}",
            arguments.get(1).expect("host"),
            arguments.get(2).expect("port")
        )
        .to_socket_addrs()
        .and_then(|mut addresses| {
            let address = addresses
                .find(|address| address.is_ipv6())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ipv6"))?;
            TcpStream::connect_timeout(&address, Duration::from_secs(2)).and_then(|mut stream| {
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                let mut reply = [0_u8; 2];
                stream.read_exact(&mut reply)
            })
        }),
        Some("udp") => UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|socket| {
            socket.connect((
                arguments.get(1).expect("host").as_str(),
                arguments.get(2).expect("port").parse().expect("port"),
            ))?;
            socket.send(b"probe").map(|_| ())
        }),
        Some("dns") => (
            arguments.get(1).expect("host").as_str(),
            arguments.get(2).expect("port").parse().expect("port"),
        )
            .to_socket_addrs()
            .and_then(|mut addresses| {
                addresses
                    .next()
                    .map(|_| ())
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "dns"))
            }),
        Some("listen-tcp") => (|| -> io::Result<()> {
            let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 7788))?;
            let (mut stream, _) = listener.accept()?;
            stream.write_all(b"ok")
        })(),
        Some("listen-tcp6") => (|| -> io::Result<()> {
            let listener = std::net::TcpListener::bind((Ipv6Addr::UNSPECIFIED, 7788))?;
            let (mut stream, _) = listener.accept()?;
            stream.write_all(b"ok")
        })(),
        Some("listen-udp") => (|| -> io::Result<()> {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 7789))?;
            let mut bytes = [0_u8; 16];
            socket.recv_from(&mut bytes).map(|_| ())
        })(),
        Some("fork") => {
            let executable = env::current_exe().expect("current executable");
            let mut children = Vec::new();
            for _ in 0..1024 {
                if let Ok(child) = Command::new(&executable).arg("sleep").spawn() {
                    children.push(child);
                } else {
                    break;
                }
            }
            writeln!(io::stdout(), "{}", children.len())
        }
        Some("child") => Command::new(env::current_exe().expect("current executable"))
            .arg("sleep")
            .spawn()
            .map(|_| ()),
        Some("child-output") => (|| -> io::Result<()> {
            Command::new(env::current_exe()?)
                .arg("late-output")
                .stdin(process::Stdio::null())
                .stdout(process::Stdio::null())
                .stderr(process::Stdio::null())
                .spawn()?;
            for _ in 0..100 {
                if fs::metadata("/output/descendant-ready").is_ok() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "descendant readiness",
            ))
        })(),
        Some("late-output") => (|| -> io::Result<()> {
            ignore_normal_termination()?;
            fs::write("/output/descendant-ready", b"ready")?;
            std::thread::sleep(Duration::from_millis(700));
            fs::write("/output/late-output", b"sentinel")
        })(),
        Some("path-exists") => arguments
            .get(1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path"))
            .and_then(fs::metadata)
            .map(|_| ()),
        Some("path-missing") => (|| -> io::Result<()> {
            let path = arguments
                .get(1)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path"))?;
            match fs::metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Ok(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "path")),
                Err(error) => Err(error),
            }
        })(),
        Some("session") => (|| -> io::Result<()> {
            let mut bytes = Vec::new();
            io::stdin().read_to_end(&mut bytes)?;
            io::stdout().write_all(&bytes)
        })(),
        Some("plugin") => io::stdout().write_all(b"plugin-ok"),
        Some("mcp") => io::stdout().write_all(b"{\"jsonrpc\":\"2.0\",\"result\":{}}\n"),
        Some("mcp-session") => (|| -> io::Result<()> {
            let stdin = io::stdin();
            let mut stdout = io::stdout().lock();
            for line in stdin.lock().lines() {
                let request = line?;
                if request.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "empty request"));
                }
                stdout.write_all(b"{\"jsonrpc\":\"2.0\",\"result\":{}}\n")?;
                stdout.flush()?;
            }
            Ok(())
        })(),
        Some("constrained-snapshot") => (|| -> io::Result<()> {
            let case_id = arguments
                .get(1)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "case"))?;
            let payload = match case_id.as_str() {
                "emit-alpha" => b"alpha\n".as_slice(),
                "emit-beta" => b"beta\n".as_slice(),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "unknown constrained case",
                    ))
                }
            };
            fs::write("/output/result.txt", payload)
        })(),
        Some("protocol") => {
            run_protocol(arguments.get(1).map(String::as_str).unwrap_or("probe-live"))
        }
        Some(path) if path.ends_with(".zen-script") => (|| -> io::Result<()> {
            let script = fs::read_to_string(path)?;
            let body = script
                .split_once('\n')
                .filter(|(shebang, _)| shebang.starts_with("#!"))
                .map(|(_, body)| body)
                .unwrap_or(&script);
            let payload = body
                .strip_prefix("PRINT ")
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "script"))?;
            io::stdout().write_all(payload.as_bytes())
        })(),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "usage")),
    };
    if let Err(error) = result {
        eprintln!("probe_error={:?}", error.kind());
        process::exit(match error.kind() {
            io::ErrorKind::InvalidInput => 21,
            io::ErrorKind::InvalidData => 22,
            io::ErrorKind::UnexpectedEof => 24,
            io::ErrorKind::BrokenPipe => 25,
            _ => 23,
        });
    }
}

#[cfg(unix)]
fn ignore_normal_termination() -> io::Result<()> {
    unsafe extern "C" {
        fn signal(signal: i32, handler: usize) -> usize;
    }
    if unsafe { signal(15, 1) } == usize::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(unix))]
fn ignore_normal_termination() -> io::Result<()> {
    Ok(())
}

fn run_protocol(executable_identity: &str) -> io::Result<()> {
    if executable_identity.is_empty()
        || executable_identity.len() > 256
        || executable_identity.chars().any(char::is_control)
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "identity"));
    }
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let (activation, _) = read_wire_frame(&mut reader)?;
    if !activation.contains("\"kind\":\"activate_v1\"") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "activate"));
    }
    write_wire_frame(
        &mut writer,
        &format!(
            "{{\"kind\":\"ready_v1\",\"pid\":{},\"executable_identity\":\"{}\"}}",
            process::id(),
            executable_identity
        ),
        &[],
    )?;
    if activation.contains("\"mode\":\"one_shot\"") {
        write_wire_frame(
            &mut writer,
            "{\"kind\":\"stdout_v1\",\"exchange_id\":null,\"payload_bytes\":10}",
            b"oneshot-ok",
        )?;
        return write_wire_frame(&mut writer, "{\"kind\":\"exit_v1\",\"code\":0}", &[]);
    }
    if !activation.contains("\"mode\":\"process_session\"") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "mode"));
    }
    loop {
        let (header, payload) = read_wire_frame(&mut reader)?;
        if header.contains("\"kind\":\"terminate_v1\"") {
            return Ok(());
        }
        if !header.contains("\"kind\":\"exchange_v1\"") {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "exchange"));
        }
        let exchange_id = json_u64(&header, "exchange_id")?;
        write_wire_frame(
            &mut writer,
            &format!(
                "{{\"kind\":\"stdout_v1\",\"exchange_id\":{exchange_id},\"payload_bytes\":{}}}",
                payload.len()
            ),
            &payload,
        )?;
        write_wire_frame(
            &mut writer,
            &format!(
                "{{\"kind\":\"reply_end_v1\",\"exchange_id\":{exchange_id},\"truncated\":false}}"
            ),
            &[],
        )?;
    }
}

fn read_wire_frame(reader: &mut impl Read) -> io::Result<(String, Vec<u8>)> {
    let mut prefix = [0_u8; 4];
    reader.read_exact(&mut prefix)?;
    let header_len = u32::from_be_bytes(prefix) as usize;
    if header_len == 0 || header_len > 64 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "header"));
    }
    let mut header = vec![0_u8; header_len];
    reader.read_exact(&mut header)?;
    let header = String::from_utf8(header)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "utf8"))?;
    let payload_len = json_u64_optional(&header, "payload_bytes")?.unwrap_or(0);
    if payload_len > 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "payload"));
    }
    let mut payload = vec![0_u8; payload_len as usize];
    reader.read_exact(&mut payload)?;
    Ok((header, payload))
}

fn write_wire_frame(writer: &mut impl Write, header: &str, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(header.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "header"))?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(header.as_bytes())?;
    writer.write_all(payload)?;
    writer.flush()
}

fn json_u64(header: &str, field: &str) -> io::Result<u64> {
    json_u64_optional(header, field)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "field"))
}

fn json_u64_optional(header: &str, field: &str) -> io::Result<Option<u64>> {
    let marker = format!("\"{field}\":");
    let Some(rest) = header.split_once(&marker).map(|(_, rest)| rest) else {
        return Ok(None);
    };
    let digits = rest
        .bytes()
        .take_while(u8::is_ascii_digit)
        .collect::<Vec<_>>();
    if digits.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "number"));
    }
    let text = std::str::from_utf8(&digits)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "number"))?;
    text.parse::<u64>()
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "number"))
}
