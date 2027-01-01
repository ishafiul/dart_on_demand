use super::*;

const SEC: Duration = Duration::from_secs(1);

struct Fleet {
    c: Choice,
    now: Instant,
}

fn load(cpu: f32) -> Load {
    Load { cpu, max_in_flight: 10, ..Load::default() }
}

/// With `copies` of `shop` that work on `busy` requests and use `cpu` cores.
fn runs(copies: usize, busy: usize, cpu: f64) -> Load {
    let a = AppLoad { copies, busy, sockets: 0, places: copies * 10, copies_most: copies, cpu, per_copy: 1.0 };
    Load { apps: HashMap::from([("shop".to_string(), a)]), ..load(20.0) }
}

impl Fleet {
    /// `home` is this node.
    fn new(loads: [Load; 3]) -> Fleet {
        let mut f = Fleet { c: Choice::default(), now: Instant::now() };
        f.c.set_nodes("home", &["eu".into(), "us".into()], f.now);
        f.say(loads);
        f
    }

    fn say(&mut self, loads: [Load; 3]) {
        for (id, l) in ["home", "eu", "us"].into_iter().zip(loads) {
            self.c.loaded(id, l, self.now);
        }
    }

    fn pick(&mut self, most: usize) -> String {
        self.pick_after(most, &[]).expect("a node")
    }

    fn pick_after(&mut self, most: usize, tried: &[&str]) -> Option<String> {
        let tried: Vec<Id> = tried.iter().map(|t| Id::from(*t)).collect();
        self.c.pick("shop", Kind::Request, most, &tried, |l| l.target != "other", self.now).map(|id| id.to_string())
    }

    fn look(&mut self, most: usize, loads: [Load; 3]) -> Vec<String> {
        self.now += SEC;
        self.say(loads);
        self.c.look(|_| most, |_, _| true, self.now).into_iter().map(|(_, id)| id.to_string()).collect()
    }
}

#[test]
fn a_new_app_starts_where_there_is_most_room() {
    assert_eq!(Fleet::new([load(50.0), load(30.0), load(20.0)]).pick(1), "us");
    assert_eq!(Fleet::new([load(29.0), load(25.0), load(20.0)]).pick(1), "home", "the way there isn't worth 9 points");
    let full = Load { memory: 95.0, ..load(1.0) };
    assert_eq!(Fleet::new([load(50.0), full, load(30.0)]).pick(1), "us", "memory counts too");
}

#[test]
fn several_new_apps_dont_all_go_to_one_node() {
    let mut f = Fleet::new([load(90.0), load(20.0), load(22.0)]);
    let now = f.now;
    let mut at = |app: &str| f.c.pick(app, Kind::Request, 1, &[], |_| true, now).unwrap().to_string();
    assert_eq!([at("a"), at("b"), at("c"), at("d")], ["eu", "us", "eu", "us"]);
}

#[test]
fn an_app_stays_where_it_runs() {
    let mut f = Fleet::new([load(1.0), runs(1, 2, 0.1), load(1.0)]);
    for _ in 0..30 {
        assert_eq!(f.pick(1), "eu", "also when it's full: one node is all it may have");
    }
}

#[test]
fn an_app_that_stopped_is_looked_for_again() {
    let mut f = Fleet::new([load(1.0), load(50.0), load(50.0)]);
    assert_eq!(f.pick(1), "home");
    f.c.done("shop", "home", Kind::Request);
    f.look(1, [load(1.0), runs(1, 0, 0.0), load(50.0)]);
    assert_eq!(f.pick(1), "home", "it may still be starting here");
    f.c.done("shop", "home", Kind::Request);
    for _ in 0..16 {
        f.look(1, [load(1.0), runs(1, 0, 0.0), load(50.0)]);
    }
    assert_eq!(f.pick(1), "eu", "it runs there");
}

#[test]
fn a_full_app_gets_another_node_and_they_share() {
    let mut f = Fleet::new([runs(1, 0, 0.1), load(30.0), load(10.0)]);
    let got: Vec<String> = (0..20).map(|_| f.pick(3)).collect();
    assert!(got[..10].iter().all(|n| n == "home"), "{got:?}");
    assert!(got[10..].iter().all(|n| n == "us"), "counted here, before the nodes say so: {got:?}");
    assert_eq!(f.pick(3), "eu");
    assert_eq!(f.c.on("shop"), ["home", "us", "eu"]);

    // Once all run it, the one with fewest requests in each copy.
    f.say([runs(1, 10, 0.5), runs(1, 1, 0.5), runs(2, 10, 0.5)]);
    f.c.done("shop", "us", Kind::Request);
    f.c.done("shop", "us", Kind::Request);
    let got: Vec<String> = (0..3).map(|_| f.pick(3)).collect();
    assert_eq!(got, ["eu", "eu", "eu"]);
    f.c.done("shop", "home", Kind::Request);
    f.c.done("shop", "home", Kind::Request);
}

#[test]
fn requests_sent_since_a_node_spoke_count() {
    // Each of them has 4, and nothing was said since.
    let mut f = Fleet::new([runs(1, 4, 0.5), runs(1, 4, 0.5), load(0.0)]);
    f.pick(2);
    f.c.apps.get_mut("shop").unwrap().nodes = vec!["home".into(), "eu".into()];
    let got: Vec<String> = (0..4).map(|_| f.pick(2)).collect();
    assert_eq!(got, ["eu", "home", "eu", "home"]);
    // The next load has them: they don't count twice.
    f.say([runs(1, 7, 0.5), runs(1, 6, 0.5), load(0.0)]);
    assert_eq!(f.pick(2), "eu");
    assert_eq!(f.pick(2), "home");
}

#[test]
fn a_node_that_cant_take_requests_gets_none() {
    let paused = Load { paused: true, ..load(0.0) };
    let stopping = Load { stopping: true, ..load(0.0) };
    assert_eq!(Fleet::new([load(80.0), paused, stopping]).pick(1), "home");
    let other = Load { target: "other".into(), ..load(0.0) };
    assert_eq!(Fleet::new([load(80.0), other, load(60.0)]).pick(1), "us", "it can't run that build");

    // One that says nothing any more.
    let mut f = Fleet::new([load(80.0), runs(1, 0, 0.1), load(10.0)]);
    assert_eq!(f.pick(1), "eu");
    f.now += 2 * SEC;
    f.c.loaded("us", load(10.0), f.now);
    assert_eq!(f.pick(1), "eu", "one look may be late");
    f.now += 2 * SEC;
    assert_eq!(f.pick(1), "us");
    assert_eq!(f.c.lost(f.now), Vec::<Id>::new());
    f.now += 6 * SEC;
    assert_eq!(f.c.lost(f.now), ["eu".into()] as [Id; 1]);

    // One that refused is asked again once it says how it is.
    let mut f = Fleet::new([load(80.0), load(10.0), load(30.0)]);
    assert_eq!(f.pick(1), "eu");
    f.c.refused("shop", "eu", Refusal::Stopping, f.now);
    assert_eq!(f.pick_after(1, &["eu"]).as_deref(), Some("us"));
}

#[test]
fn an_app_that_doesnt_start_somewhere_goes_elsewhere_for_a_while() {
    let mut f = Fleet::new([load(80.0), load(10.0), load(30.0)]);
    assert_eq!(f.pick(1), "eu");
    f.c.refused("shop", "eu", Refusal::Failed, f.now);
    assert_eq!(f.pick_after(1, &["eu"]).as_deref(), Some("us"));
    f.c.refused("shop", "us", Refusal::Failed, f.now);
    f.c.refused("shop", "home", Refusal::Failed, f.now);
    assert_eq!(f.pick_after(1, &["eu", "us"]), None);
    assert_eq!(f.pick(1), "eu", "it failed everywhere: any is as good");
}

#[test]
fn full_everywhere_ends_after_each_was_asked() {
    let mut f = Fleet::new([runs(1, 10, 0.5), runs(1, 10, 0.5), runs(1, 10, 0.5)]);
    let mut tried: Vec<String> = Vec::new();
    while let Some(n) = f.pick_after(3, &tried.iter().map(String::as_str).collect::<Vec<_>>()) {
        f.c.done("shop", &n, Kind::Request);
        tried.push(n);
    }
    tried.sort();
    assert_eq!(tried, ["eu", "home", "us"]);
    let mut f = Fleet::new([runs(1, 10, 0.5), load(0.0), load(0.0)]);
    assert_eq!(f.pick(1), "home");
    assert_eq!(f.pick_after(1, &["home"]), None, "one node is all it may have");
}

#[test]
fn an_app_at_full_speed_gets_another_node() {
    let busy = || [runs(2, 4, 1.95), load(30.0), load(10.0)];
    let mut f = Fleet::new(busy());
    f.pick(2);
    assert_eq!(f.look(2, busy()), Vec::<String>::new(), "a moment isn't enough");
    assert_eq!(f.look(2, busy()), ["us"]);
    assert_eq!(f.pick(2), "home", "it doesn't wait for the other to start");
    assert_eq!(f.look(2, busy()), Vec::<String>::new(), "no more than it may have");
    assert_eq!(f.look(2, [runs(2, 4, 1.95), load(30.0), runs(1, 0, 0.0)]), Vec::<String>::new());
    assert_eq!(f.pick(2), "us");

    // While copies can still start here, they do first.
    let mut room = runs(2, 4, 1.95);
    room.apps.get_mut("shop").unwrap().copies_most = 4;
    let mut f = Fleet::new([room.clone(), load(30.0), load(10.0)]);
    f.pick(2);
    for _ in 0..5 {
        assert_eq!(f.look(2, [room.clone(), load(30.0), load(10.0)]), Vec::<String>::new());
    }
}

#[test]
fn a_node_that_isnt_needed_gets_no_more() {
    let mut f = Fleet::new([runs(1, 10, 0.9), load(50.0), load(10.0)]);
    f.pick(2);
    assert_eq!(f.c.on("shop"), ["home"]);
    f.c.done("shop", "home", Kind::Request);
    let n = f.pick_after(2, &["home"]).unwrap();
    f.c.done("shop", &n, Kind::Request);
    assert_eq!(f.c.on("shop"), ["home", "us"]);

    let quiet = || [runs(1, 1, 0.2), load(50.0), runs(1, 1, 0.2)];
    for _ in 0..40 {
        f.look(2, quiet());
    }
    assert_eq!(f.c.on("shop"), ["home", "us"], "15 s to start, then 30 quiet ones");
    f.look(2, [runs(1, 1, 0.5), load(50.0), runs(1, 1, 0.3)]);
    for _ in 0..29 {
        f.look(2, quiet());
    }
    assert_eq!(f.c.on("shop"), ["home", "us"], "one would have been too busy meanwhile");
    f.look(2, quiet());
    assert_eq!(f.c.on("shop"), ["home"]);
    assert_eq!(f.pick(2), "home");

    // Needed again: first where it still runs.
    f.say([runs(1, 10, 0.9), load(0.0), runs(1, 0, 0.0)]);
    assert_eq!(f.pick_after(2, &["home"]).as_deref(), Some("us"));
}

#[test]
fn sockets_go_where_there_are_fewest() {
    let mut f = Fleet::new([runs(1, 3, 0.1), runs(1, 0, 0.1), load(0.0)]);
    f.pick(2);
    f.c.apps.get_mut("shop").unwrap().nodes = vec!["home".into(), "eu".into()];
    let now = f.now;
    let mut socket = || f.c.pick("shop", Kind::Socket, 2, &[], |_| true, now).unwrap().to_string();
    assert_eq!([socket(), socket(), socket()], ["eu", "home", "eu"]);
}
