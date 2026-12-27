/// Returns true for `localhost`, loopback IP literals, and the shortened IPv4 forms
/// (`127.1`, `127.0.1`) that bind addresses accept.
pub fn is_loopback_address(address: &str) -> bool {
    let address = address.trim();
    let address =
        address.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')).unwrap_or(address);
    if address.eq_ignore_ascii_case("localhost")
        || address.parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback())
    {
        return true;
    }

    // IPv4 also accepts shortened forms such as 127.1 and 127.0.1.
    let mut octets = address.split('.').map(str::parse::<u32>);
    if octets.next() != Some(Ok(127)) {
        return false;
    }
    match (octets.next(), octets.next(), octets.next(), octets.next()) {
        (Some(Ok(rest)), None, None, None) => rest <= 0x00ff_ffff,
        (Some(Ok(second)), Some(Ok(rest)), None, None) => second <= 0xff && rest <= 0xffff,
        (Some(Ok(second)), Some(Ok(third)), Some(Ok(fourth)), None) => {
            second <= 0xff && third <= 0xff && fourth <= 0xff
        }
        _ => false,
    }
}
