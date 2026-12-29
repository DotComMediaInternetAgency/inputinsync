package com.inputinsync.app.net

/** Where a computer listens for InputInSync devices. */
data class HostAddress(val host: String, val port: Int = DEFAULT_PORT) {
    override fun toString(): String = if (':' in host) "[$host]:$port" else "$host:$port"

    companion object {
        const val DEFAULT_PORT = 7445

        /** Accepts `host`, `host:port`, `[v6]:port` and a bare IPv6 address. */
        fun parse(input: String): HostAddress? {
            val text = input.trim()
            if (text.isEmpty() || text.any { it.isWhitespace() || it == '/' }) return null
            if (text.startsWith("[")) {
                val end = text.indexOf(']')
                if (end < 2) return null
                val rest = text.substring(end + 1)
                if (rest.isEmpty()) return HostAddress(text.substring(1, end))
                val port = rest.removePrefix(":").takeIf { rest.startsWith(":") }?.toPort() ?: return null
                return HostAddress(text.substring(1, end), port)
            }
            if (text.count { it == ':' } != 1) return HostAddress(text)
            val (host, port) = text.split(':')
            if (host.isEmpty()) return null
            return HostAddress(host, port.toPort() ?: return null)
        }

        private fun String.toPort(): Int? = toIntOrNull()?.takeIf { it in 1..65535 }
    }
}
