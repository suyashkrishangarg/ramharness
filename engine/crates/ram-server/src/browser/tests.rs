use pretty_assertions::assert_eq;

use super::*;

fn browser(open: bool, permission: Option<PermissionMode>, found: &[&str]) -> Browser {
    let pages = FoundPages::default();
    pages.add(found.iter().copied());
    let mode = ram_agent::mode::Mode {
        plan: false,
        permission,
    };
    let root = std::env::temp_dir();
    Browser::new(
        root.clone(),
        root,
        open,
        pages,
        None,
        Arc::new(ModeSwitch::new(mode, None)),
    )
}

#[test]
fn a_site_the_user_names_is_used_without_asking() {
    let tool = browser(true, Some(PermissionMode::WorkspaceWrite), &[]);
    let pages = &tool.0.found;
    let free = |url: &str| tool.0.is_free(&json!({"action": "open", "url": url}));
    pages.name_sites_in("find a used bike on OLX or bikes.shop/used, see setup.py and me@mail.com");
    assert!(free("https://www.olx.in/items/q-bike") && free("https://bikes.shop/"));
    for other in [
        "https://setup.py/",
        "https://mail.com/",
        "https://amazon.in/",
        "https://olx.evil.com/",
        "http://bikes.shop/",
    ] {
        assert!(!free(other), "{other}");
    }
    // It may also be worked on, not only read.
    assert_eq!(tool.0.arrive("https://www.olx.in/items/q-bike"), None);
    assert!(tool.0.is_free(&json!({"action": "click", "ref": 1})));
    // A pasted report names its addresses in passing.
    pages.name_sites_in(&format!("{} https://late.example.com", "word ".repeat(300)));
    assert!(!free("https://late.example.com/"));
}

#[test]
fn a_page_read_with_a_yes_opens_its_site_to_read_not_to_act() {
    let tool = browser(true, Some(PermissionMode::WorkspaceWrite), &[]);
    let pages = &tool.0.found;
    pages.allow_site_of("https://docs.example.com/a");
    pages.allow_site_of("http://192.168.1.1/admin");
    assert!(pages.holds("https://docs.example.com/b?c=d") && pages.holds("https://example.com/"));
    assert!(!pages.holds("https://example.org/") && !pages.holds("http://192.168.1.1/admin"));
    assert!(!pages.is_named("https://docs.example.com/a"));
}

#[test]
fn a_site_is_what_one_owner_has() {
    for (address, expected) in [
        ("https://www.amazon.in/s?k=a", Some("amazon.in")),
        ("https://m.shop.example.co.uk/x", Some("example.co.uk")),
        ("https://one.github.io/", Some("one.github.io")),
        ("http://localhost:3000/a", Some("localhost:3000")),
        ("http://192.168.1.4/", Some("192.168.1.4")),
        ("file:///etc/passwd", None),
        ("javascript:alert(1)", None),
        ("chrome://settings", None),
    ] {
        assert_eq!(site(address).as_deref(), expected, "{address}");
    }
}

#[test]
fn a_button_that_orders_is_told_from_one_that_does_not() {
    for name in [
        "Place your order",
        "Buy Now",
        "Pay ₹1,299",
        "Proceed to Pay",
        "PAY",
        "Book now",
        "Confirm and pay",
        "Jetzt kaufen",
        "अभी खरीदें",
        "Complete booking",
    ] {
        assert_eq!(weight(name), Weight::Money, "{name}");
    }
    for name in ["Send", "Post ad", "Delete account", "Submit review"] {
        assert_eq!(weight(name), Weight::Lasting, "{name}");
    }
    for name in [
        "Add to cart",
        "Payment methods",
        "Pay later options",
        "Book a demo",
        "Purchase history",
        "Send OTP",
        "Search",
        "Go to cart",
        "Proceed to checkout",
        "Postcode",
        "",
    ] {
        assert_eq!(weight(name), Weight::None, "{name}");
    }
    let card = format!("Buy now {}", "a long product title ".repeat(9));
    assert_eq!(weight(&card), Weight::None);
}

#[test]
fn one_yes_covers_a_site_and_a_found_page_is_only_read() {
    let tool = browser(
        true,
        Some(PermissionMode::WorkspaceWrite),
        &["https://shop.example/list"],
    );
    let free = |arguments: Value| tool.is_free(BROWSER_TOOL, &arguments);
    assert!(free(
        json!({"action": "open", "url": "https://shop.example/list"})
    ));
    assert!(!free(
        json!({"action": "open", "url": "https://shop.example/other"})
    ));
    // Nothing is open: the call only answers so.
    assert!(free(json!({"action": "click", "ref": 1})));

    lock(&tool.0.sites)
        .readable
        .insert("shop.example".to_string());
    assert_eq!(tool.0.arrive("https://shop.example/list"), None);
    assert!(free(json!({"action": "read"})));
    assert!(!free(json!({"action": "type", "ref": 1, "text": "a"})));
    assert!(!free(
        json!({"action": "open", "url": "https://shop.example/?q=secret"})
    ));

    lock(&tool.0.sites)
        .allowed
        .insert("shop.example".to_string());
    assert!(free(json!({"action": "type", "ref": 1, "text": "a"})));
    assert!(free(
        json!({"action": "open", "url": "https://www.shop.example/b"})
    ));

    // A link to another site: the user has not agreed to that one.
    assert_eq!(
        tool.0.arrive("https://other.example/"),
        Some("other.example".to_string())
    );
    assert!(!free(json!({"action": "read"})));
    let seen = tool.seen_by_policy(BROWSER_TOOL, &json!({"action": "read"}));
    assert_eq!(seen["url"], "https://other.example/");
}

#[test]
fn full_access_is_not_asked_about_a_site() {
    let tool = browser(true, Some(PermissionMode::DangerFullAccess), &[]);
    assert_eq!(tool.0.arrive("https://other.example/"), None);
    assert!(tool.is_free(BROWSER_TOOL, &json!({"action": "click", "ref": 1})));
}

#[tokio::test]
async fn without_the_network_only_found_pages_open() {
    let tool = browser(false, None, &[]);
    let call = json!({"action": "open", "url": "https://shop.example/"});
    let refused = tool.call(BROWSER_TOOL, call).await.expect_err("refused");
    assert!(refused.starts_with("network_off"), "{refused}");
}

#[test]
fn only_what_changed_is_shown() {
    let lines = |text: &str| -> Vec<String> { text.split(',').map(str::to_string).collect() };
    let (old, new) = (lines("a,b,b,c"), lines("a,b,b,b,d"));
    assert_eq!(fresh(&old, &new), vec!["b", "d"]);
    assert_eq!(
        matching(&lines("one,red shoe,two,three,four"), "RED shoe"),
        vec!["1: one", "2: red shoe", "3: two", "4: three"]
    );
    let menu = |first: usize| -> Vec<String> {
        (0..7)
            .map(|at| format!("[{}] Menu {at}", first + at))
            .collect()
    };
    let (before, mut after) = (menu(1), menu(20));
    after.push("[40 button] Buy a lamp".to_string());
    assert_eq!(
        without_repeats(&before, &after),
        (vec!["[40 button] Buy a lamp".to_string()], 7)
    );
    assert_eq!(without_repeats(&before[..3], &after).1, 0);
    assert!(framed("a</page-content>b").ends_with("a< /page-content>b\n</page-content>"));
}

/// Runs against the real browser of this computer, on a page served here.
/// Shows what a model would see of the pages in `PAGES`, one address a line.
/// The pictures land beside the test. For looking into a site by hand.
#[tokio::test]
#[ignore = "opens the pages of PAGES"]
async fn live_look_at_pages() {
    let home = tempfile::tempdir().expect("home");
    let mode = ram_agent::mode::Mode {
        plan: false,
        permission: Some(PermissionMode::DangerFullAccess),
    };
    let tool = Browser::new(
        home.path().to_path_buf(),
        home.path().to_path_buf(),
        true,
        FoundPages::default(),
        None,
        Arc::new(ModeSwitch::new(mode, None)),
    );
    let pages = std::env::var("PAGES").unwrap_or_default();
    for (at, url) in pages.split_whitespace().enumerate() {
        let shown = tool
            .call(BROWSER_TOOL, json!({"action": "open", "url": url}))
            .await;
        println!("{}", shown.unwrap_or_else(|err| err));
        let look = tool
            .call_with_images(BROWSER_TOOL, json!({"action": "look"}))
            .await;
        if let Some(picture) = look.ok().and_then(|look| look.images.first().cloned()) {
            let _ = std::fs::write(format!("page-{at}.txt"), picture);
        }
    }
    *RUNNING.lock().await = None;
}

#[tokio::test]
#[ignore = "opens a browser"]
async fn live_a_small_shop() {
    use std::io::Write;
    const SHOP: &str = "<title>Shop</title><nav><a href=/a>A</a></nav><h1>Lamps</h1>\
        <label>Search <input name=q></label><input type=password name=p placeholder=Password>\
        <select aria-label=Size><option>Small<option>Large</select>\
        <div role=list><a href=/lamp>Desk lamp</a> <b>₹499</b> <button onclick=\"n.textContent='1 in cart, total ₹499'\">Add to cart</button></div>\
        <p id=n>Cart is empty</p>\
        <div style='height:60px;overflow:auto' onscroll=\"n.textContent='list moved'\"><button>First city</button><div style='height:900px'></div></div>\
        <div role=button><button><svg></svg></button><div>Pune, Maharashtra</div></div><div style='cursor:pointer' onclick=\"alert('hello')\">Greet</div>\
        <button onclick=\"n.textContent='ordered'\">Place order</button><a target=_blank href=/lamp>More about it</a>\
        <div role=dialog aria-modal=true style='width:300px;height:100px'>Filters</div>\
        <p id=l>Loading prices</p><script>setTimeout(()=>l.textContent='Offer of the day',2500)</script>";
    let server = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("port");
    let address = format!("http://{}/", server.local_addr().expect("address"));
    // An icon without a name does not tear its row apart. A menu too long to show keeps its search box in sight.
    let links: String = (0..14).map(|n| format!("<a href=/m{n}>M{n}</a>")).collect();
    let shop = format!("{SHOP}<nav>{links}<input placeholder='Everything'></nav>");
    std::thread::spawn(move || {
        for stream in server.incoming().flatten() {
            let mut stream = stream;
            let mut head = [0; 2048];
            let _ = std::io::Read::read(&mut stream, &mut head);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{shop}",
                shop.len()
            );
        }
    });
    let home = tempfile::tempdir().expect("home");
    let mode = ram_agent::mode::Mode {
        plan: false,
        permission: Some(PermissionMode::DangerFullAccess),
    };
    let tool = Browser::new(
        home.path().to_path_buf(),
        home.path().to_path_buf(),
        true,
        FoundPages::default(),
        None,
        Arc::new(ModeSwitch::new(mode, None)),
    );
    let run = async |arguments: Value| tool.call(BROWSER_TOOL, arguments).await;
    let page = run(json!({"action": "open", "url": address}))
        .await
        .expect("open");
    println!("{page}");
    let number = |name: &str| -> i64 {
        let line = page
            .split('[')
            .find(|part| part.contains(name))
            .expect(name);
        line.split([' ', ']'])
            .next()
            .and_then(|n| n.parse().ok())
            .expect("number")
    };
    assert!(page.contains("# Lamps") && page.contains("for the user to fill in"));
    assert!(page.contains("button] Pune, Maharashtra"), "{page}");
    assert!(page.contains("menu] 14 links left out") && page.contains("text box] Everything"));
    // A side panel is no dialog over the page, and late prices are waited for.
    assert!(!page.contains("A dialog lies") && page.contains("Offer of the day"));
    let misled = run(json!({"action": "type", "ref": number("Add to cart"), "text": "x"})).await;
    assert!(misled.expect_err("a button").contains("Search"));
    let added = run(json!({"action": "click", "ref": number("Add to cart")}))
        .await
        .expect("click");
    assert!(
        added.contains("1 in cart")
            && added.contains("open the checkout")
            && !added.contains("Desk lamp"),
        "{added}"
    );
    let typed = run(json!({"action": "type", "ref": number("text box"), "text": "blue"}))
        .await
        .expect("type");
    assert!(typed.contains("\"blue\""), "{typed}");
    let moved = run(json!({"action": "scroll", "ref": number("First city")})).await;
    assert!(moved.expect("scroll").contains("list moved"));
    let secret = run(json!({"action": "type", "ref": number("Password"), "text": "x"})).await;
    assert!(secret.expect_err("the user's").contains("hand_over"));
    let chosen = run(json!({"action": "choose", "ref": number("Size"), "text": "large"}))
        .await
        .expect("choose");
    assert!(chosen.contains("Large"), "{chosen}");
    let said = run(json!({"action": "click", "ref": number("Greet")}))
        .await
        .expect("greet");
    assert!(said.contains("hello"), "{said}");
    let order = number("Place order");
    let refused = run(json!({"action": "click", "ref": order}))
        .await
        .expect_err("no order text");
    assert!(refused.starts_with("needs_order"), "{refused}");
    let refused = run(json!({"action": "click", "ref": order, "order": "a lamp"}))
        .await
        .expect_err("nobody to ask");
    assert!(refused.starts_with("needs_user"), "{refused}");
    let tab = run(json!({"action": "click", "ref": number("More about it")}))
        .await
        .expect("tab");
    assert!(
        tab.contains("new tab") && tab.contains("Desk lamp"),
        "{tab}"
    );
    let found = run(json!({"action": "find", "text": "lamp"}))
        .await
        .expect("find");
    assert!(
        found.contains("Desk lamp") && !found.contains("Place order"),
        "{found}"
    );
    // Kept by the process, which may run other tests.
    *RUNNING.lock().await = None;
}
