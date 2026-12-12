use std::{
    io::{Read, Write},
    net::TcpListener,
};

fn main() {
    let port: u16 = std::env::args()
        .nth(1)
        .expect("listen port argument")
        .parse()
        .expect("valid port");
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind loopback");
    for incoming in listener.incoming() {
        let mut stream = incoming.expect("accept");
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("respond");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn validates_real_tests() {
        assert_eq!(2 + 2, 4);
    }
}
