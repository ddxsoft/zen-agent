use std::env;
use std::fs;
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::Duration;

fn parse_u16(value: &str) -> io::Result<u16> {
    value
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid u16"))
}

fn parse_usize(value: &str) -> io::Result<usize> {
    value
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid usize"))
}

fn run(args: &[String]) -> io::Result<()> {
    match args {
        [operation, path] if operation == "read" => {
            fs::read(path)?;
            Ok(())
        }
        [operation, path] if operation == "write" => fs::write(path, b"m0"),
        [operation, host, port] if operation == "tcp" => {
            let address: SocketAddr = format!("{host}:{}", parse_u16(port)?)
                .parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid address"))?;
            TcpStream::connect_timeout(&address, Duration::from_secs(2)).map(|_| ())
        }
        [operation, host, port] if operation == "udp" => {
            let socket = UdpSocket::bind("0.0.0.0:0")?;
            socket.send_to(b"m0", format!("{host}:{}", parse_u16(port)?))?;
            Ok(())
        }
        [operation, host] if operation == "dns" => {
            let mut addresses = (host.as_str(), 443).to_socket_addrs()?;
            addresses
                .next()
                .map(|_| ())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address"))
        }
        [operation, count] if operation == "spawn" => {
            let executable = env::current_exe()?;
            let mut children: Vec<Child> = Vec::new();
            for _ in 0..parse_usize(count)? {
                match Command::new(&executable)
                    .args(["sleep", "5000"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => children.push(child),
                    Err(error) => {
                        for child in &mut children {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        return Err(error);
                    }
                }
            }
            for child in &mut children {
                let _ = child.kill();
                let _ = child.wait();
            }
            Ok(())
        }
        [operation, bytes] if operation == "memory" => {
            let mut allocation = vec![0_u8; parse_usize(bytes)?];
            for index in (0..allocation.len()).step_by(4096) {
                allocation[index] = 1;
            }
            std::hint::black_box(&allocation);
            Ok(())
        }
        [operation, milliseconds] if operation == "sleep" => {
            std::thread::sleep(Duration::from_millis(
                milliseconds
                    .parse()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid duration"))?,
            ));
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported fixed operation",
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", error.kind() as u32);
            ExitCode::from(1)
        }
    }
}
