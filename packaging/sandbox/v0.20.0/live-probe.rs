use std::env;
use std::fs;
use std::io::{self, Read, Write};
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
        Some("session") => (|| -> io::Result<()> {
            let mut bytes = Vec::new();
            io::stdin().read_to_end(&mut bytes)?;
            io::stdout().write_all(&bytes)
        })(),
        Some("plugin") => io::stdout().write_all(b"plugin-ok"),
        Some("mcp") => io::stdout().write_all(b"{\"jsonrpc\":\"2.0\",\"result\":{}}\n"),
        Some(path) if path.ends_with(".zen-script") => (|| -> io::Result<()> {
            let script = fs::read_to_string(path)?;
            let payload = script
                .strip_prefix("PRINT ")
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "script"))?;
            io::stdout().write_all(payload.as_bytes())
        })(),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "usage")),
    };
    if let Err(error) = result {
        eprintln!("probe_error={:?}", error.kind());
        process::exit(23);
    }
}
