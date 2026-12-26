//! Puts `FREEREALMS_SERVER_RELEASE` into every build: the tag of the release whose server is inside the
//! app. The download's plan names it, so the two cannot differ; a tag that is set by hand must agree.
fn main() {
    const NAME: &str = "FREEREALMS_SERVER_RELEASE";
    const PLAN: &str = "../fetch/client.plan";
    println!("cargo:rerun-if-changed={PLAN}");
    println!("cargo:rerun-if-env-changed={NAME}");
    let plan = std::fs::read_to_string(PLAN).expect("the download's plan");
    let tag = plan.lines().find_map(|line| line.strip_prefix("release ")?.split(' ').next());
    let tag = tag.expect("the plan names its release");
    if let Ok(set) = std::env::var(NAME) {
        assert_eq!(set, tag, "{NAME} is not the release that {PLAN} downloads");
    }
    println!("cargo:rustc-env={NAME}={tag}");
}
