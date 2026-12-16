//! [`RefusedPort`], for tests: here and through [`crate::testing`].

/// A local port where every connection is refused, for as long as this lives.
///
/// The socket is bound and never listens: a connect is refused at once, and no other socket can
/// take the port meanwhile. Binding a port, releasing it and then using its address as "closed"
/// races: a test running in parallel can bind the freed port in between, and then something
/// answers (main's CI, 12-16: `an_api_that_can_t_be_reached_is_502_and_says_nothing_was_created`
/// got an answer).
#[derive(Debug)]
pub struct RefusedPort {
    _socket: tokio::net::TcpSocket,
    address: std::net::SocketAddr,
}

impl RefusedPort {
    /// A port on 127.0.0.1, held until this is dropped.
    ///
    /// # Panics
    /// If no local port can be bound.
    #[must_use]
    pub fn new() -> Self {
        let socket = tokio::net::TcpSocket::new_v4().expect("a TCP socket");
        socket
            .bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
            .expect("bind a local port");
        let address = socket.local_addr().expect("local address");
        Self {
            _socket: socket,
            address,
        }
    }

    /// Its address, `127.0.0.1:<port>`.
    #[must_use]
    pub fn address(&self) -> std::net::SocketAddr {
        self.address
    }

    /// Its port.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// `http://127.0.0.1:<port>`.
    #[must_use]
    pub fn base(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Default for RefusedPort {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod refused_port_tests {
    use super::RefusedPort;

    #[test]
    fn it_refuses_and_no_one_else_can_take_it_while_held() {
        let refused = RefusedPort::new();
        assert_ne!(refused.port(), 0);
        assert_eq!(
            refused.base(),
            format!("http://127.0.0.1:{}", refused.port())
        );
        let connect = std::net::TcpStream::connect(refused.address()).unwrap_err();
        assert_eq!(connect.kind(), std::io::ErrorKind::ConnectionRefused);
        let bind = std::net::TcpListener::bind(refused.address()).unwrap_err();
        assert_eq!(bind.kind(), std::io::ErrorKind::AddrInUse);
        // Released, the port is free again: what the old pattern relied on, and what a parallel
        // test could take.
        let address = refused.address();
        drop(refused);
        drop(std::net::TcpListener::bind(address).unwrap());
    }
}
