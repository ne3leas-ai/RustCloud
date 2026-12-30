#[cfg(feature = "webview-login")]
pub fn run_login_webview(signup: bool) -> i32 {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::WindowBuilder;
    use wry::{WebContext, WebViewBuilder};

    let storage = crate::storage::Storage::init();
    let webview_dir = storage.data_dir.join("webview");
    let _ = std::fs::create_dir_all(&webview_dir);

    let event_loop = EventLoop::new();
    let title = if signup {
        "Регистрация в SoundCloud — RustCloud"
    } else {
        "Вход в SoundCloud — RustCloud"
    };

    let window = match WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(500.0, 740.0))
        .with_min_inner_size(LogicalSize::new(420.0, 560.0))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Failed to create login window: {e}");
            return 1;
        }
    };

    let start_url = if signup {
        "https://soundcloud.com/signin?signup=true"
    } else {
        "https://soundcloud.com/signin"
    };

    let mut web_context = WebContext::new(Some(webview_dir));
    let webview = match WebViewBuilder::with_web_context(&mut web_context)
        .with_url(start_url)
        .build(&window)
    {
        Ok(wv) => wv,
        Err(e) => {
            eprintln!("Failed to initialize WebView: {e}");
            return 1;
        }
    };

    let mut last_check = Instant::now();
    let check_interval = Duration::from_millis(450);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + check_interval);

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {
                if last_check.elapsed() >= check_interval {
                    last_check = Instant::now();
                    for url in ["https://soundcloud.com", "https://secure.soundcloud.com"] {
                        if let Ok(cookies) = webview.cookies_for_url(url) {
                            if let Some(tok) = cookies
                                .into_iter()
                                .find(|c| c.name() == "oauth_token" && !c.value().trim().is_empty())
                                .map(|c| c.value().trim().to_string())
                            {
                                let _ = writeln!(std::io::stdout(), "RUSTCLOUD_OAUTH:{tok}");
                                let _ = std::io::stdout().flush();
                                *control_flow = ControlFlow::Exit;
                                // Exit promptly so the parent process receives the token and WebView frees RAM.
                                std::process::exit(0);
                            }
                        }
                    }
                }
            }
        }
    });
}

#[cfg(not(feature = "webview-login"))]
pub fn run_login_webview(_signup: bool) -> i32 {
    eprintln!("Built without webview-login feature");
    2
}
