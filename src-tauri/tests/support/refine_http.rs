use serde_json::Value;
use tokio::{
  io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
  net::TcpListener,
  task::JoinHandle,
};

/// An actual HTTP exchange, with only the external model replaced. Return the request for assertions.
pub async fn once(path: &'static str, response: Value) -> (String, JoinHandle<Value>) {
  let (base, raw) = exchange(path, "200 OK", "", response.to_string()).await;
  (
    base,
    tokio::spawn(async move { serde_json::from_slice(&raw.await.unwrap().1).unwrap() }),
  )
}

pub async fn exchange(
  path: &'static str,
  status: &'static str,
  extra_headers: &str,
  body: String,
) -> (String, JoinHandle<(String, Vec<u8>)>) {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  let extra_headers = extra_headers.to_owned();
  let task = tokio::spawn(async move {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim_end(), format!("POST {path} HTTP/1.1"));
    let mut length = None;
    let mut headers = String::new();
    loop {
      line.clear();
      assert!(reader.read_line(&mut line).await.unwrap() > 0);
      if line == "\r\n" {
        break;
      }
      if let Some((name, value)) = line.split_once(':') {
        if name.eq_ignore_ascii_case("content-length") {
          length = Some(value.trim().parse::<usize>().unwrap());
        }
      }
      headers.push_str(&line);
    }
    let mut bytes = vec![0; length.unwrap()];
    reader.read_exact(&mut bytes).await.unwrap();
    let reply = format!(
      "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
      body.len()
    );
    reader.get_mut().write_all(reply.as_bytes()).await.unwrap();
    (headers, bytes)
  });
  (base, task)
}
