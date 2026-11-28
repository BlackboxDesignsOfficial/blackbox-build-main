mod ship_flow_tests {
    use super::*;

    #[test]
    fn parse_github_owner_repo_ssh_https() {
        assert_eq!(
            parse_github_owner_repo("git@github.com:example-org/blackbox-build.git").as_deref(),
            Some("example-org/blackbox-build")
        );
        assert_eq!(
            parse_github_owner_repo("https://github.com/sonnemusk/blackbox-build.git").as_deref(),
            Some("sonnemusk/blackbox-build")
        );
    }

    #[test]
    fn build_gh_head_fork_vs_same() {
        assert_eq!(
            build_gh_head_ref(
                "feat/wt-ship-flow",
                Some("sonnemusk/blackbox-build"),
                Some("example-org/blackbox-build"),
            ),
            "sonnemusk:feat/wt-ship-flow"
        );
        assert_eq!(
            build_gh_head_ref(
                "feat/x",
                Some("example-org/blackbox-build"),
                Some("example-org/blackbox-build"),
            ),
            "feat/x"
        );
    }

    #[test]
    fn parse_gh_pr_url_extracts() {
        let out = "Creating pull request for feat/x into main in example-org/blackbox-build\n\nhttps://github.com/example-org/blackbox-build/pull/99\n";
        assert_eq!(
            parse_gh_pr_url(out).as_deref(),
            Some("https://github.com/example-org/blackbox-build/pull/99")
        );
        assert!(parse_gh_pr_url("nope").is_none());
    }

    #[test]
    fn build_git_push_args_ok() {
        let a = build_git_push_args("/Users/me/repo").unwrap();
        assert_eq!(
            a,
            vec!["-C", "/Users/me/repo", "push", "-u", "origin", "HEAD"]
        );
        assert!(build_git_push_args("").is_err());
        assert!(build_git_push_args("-C").is_err());
    }

    #[test]
    fn build_gh_pr_create_args_fork_shape() {
        let a = build_gh_pr_create_args(
            "feat: ship",
            "body",
            true,
            "main",
            Some("sonnemusk:feat/wt-ship-flow"),
            Some("example-org/blackbox-build"),
        )
        .unwrap();
        assert!(a.windows(2).any(|w| w == ["--repo", "example-org/blackbox-build"]));
        assert!(a
            .windows(2)
            .any(|w| w == ["--head", "sonnemusk:feat/wt-ship-flow"]));
        assert!(a.iter().any(|x| x == "--draft"));
        assert!(a.windows(2).any(|w| w == ["--title", "feat: ship"]));
    }

    #[test]
    fn sanitize_pr_title_required() {
        assert!(sanitize_pr_title("  ").is_err());
        assert_eq!(sanitize_pr_title("Hello\nworld").unwrap(), "Hello world");
    }
}
