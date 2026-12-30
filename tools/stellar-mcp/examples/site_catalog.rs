//! Export the live catalog without opening a project or starting an MCP session.
fn main() {
    println!(
        "{}",
        stellar_mcp::json::write(&stellar_mcp::catalog::catalog_snapshot())
    );
}
