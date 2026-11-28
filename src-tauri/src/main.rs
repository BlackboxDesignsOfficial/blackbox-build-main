// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `--neuro-mcp`: the Grok CLI launched us as its neurosymbolic MCP server
    // (stdio). Serve tools and exit; never open a window.
    if blackbox_build_lib::neuro_mcp_requested() {
        blackbox_build_lib::neuro_mcp_run();
        return;
    }
    blackbox_build_lib::run();
}
