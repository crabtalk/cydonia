//! The HTTP client gpui fetches pictures through.

use bezel::gpui::{
    self, TestAppContext,
    http_client::{AsyncBody, HttpClient as _, StatusCode},
};
use cydonia_gui::model::http::Client;
use futures::AsyncReadExt as _;
use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::TcpListener,
};

/// A server that moves `/moved` to `/missing`, which it does not have.
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
            }
            let answer = match line.split(' ').nth(1) {
                Some("/moved") => {
                    "HTTP/1.1 302 Found\r\nLocation: /missing\r\nContent-Length: 0\r\n\r\n"
                }
                _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n\r\ngone",
            };
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    address
}

/// A redirect is followed only when the request asks, and a status of 400 and
/// up answers as a response, with its body.
#[gpui::test]
async fn redirects_follow_the_request_and_statuses_are_responses(cx: &mut TestAppContext) {
    let address = server();
    let client = Client::new(cx.background_executor.clone());
    let moved = format!("{address}/moved");

    let held = client
        .get(&moved, AsyncBody::empty(), false)
        .await
        .expect("a response");
    assert_eq!(held.status(), StatusCode::FOUND);

    let mut followed = client
        .get(&moved, AsyncBody::empty(), true)
        .await
        .expect("a response");
    assert_eq!(followed.status(), StatusCode::NOT_FOUND);
    let mut body = String::new();
    followed.body_mut().read_to_string(&mut body).await.unwrap();
    assert_eq!(body, "gone");
}
