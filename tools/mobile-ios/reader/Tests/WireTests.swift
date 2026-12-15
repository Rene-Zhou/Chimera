import Foundation

@main
struct WireTests {
    static func main() {
        var count = 0
        func check(_ condition: Bool, line: UInt = #line) {
            precondition(condition, "断言失败，行 \(line)")
            count += 1
        }
        let scope = ReaderScope(book: String(repeating: "a", count: 64))
        let next = ReaderScope(book: String(repeating: "a", count: 64))
        check(next.prefix != scope.prefix && next.bind != scope.bind)
        check(scope.prefix.split(separator: "/").last?.count == 43)
        check(scope.suffix(next.prefix + "index.htm") == nil)
        check(scope.suffix(scope.prefix + "index.htm?") == "index.htm?")
        check(scope.suffix("chm://localhost:443/" + scope.prefix) == nil)
        check(scope.suffix(scope.prefix + String(repeating: "a", count: 17000)) == nil)

        var wire = ReaderWire(scope: scope)
        func receive(_ seq: Int, _ detail: String, bind: String? = nil) -> ReaderEvent? {
            wire.accept(#"{"r":1,"bind":"\#(bind ?? scope.bind)","seq":\#(seq),\#(detail)}"#)
        }
        let boot = #"{"r":1,"kind":"boot"}"#
        let attached = #""kind":"attached","bridge":1"#
        check(wire.command("init", [:]) == nil)
        check(wire.accept(boot) != nil && wire.accept(boot) == nil)
        check(receive(1, attached) == nil)
        check(wire.command("init", [:]) != nil && wire.command("init", [:]) == nil)
        check(wire.command("load", [:]) == nil)
        check(receive(1, attached, bind: next.bind) == nil)
        check(receive(2, attached) == nil)
        check(receive(1, attached) != nil && receive(1, attached) == nil)
        check(wire.command("content", [:]) == nil)
        check(wire.command("load", [:]) != nil && wire.doc == 1 && wire.load == 1)

        let ready = #""kind":"content","doc":1,"load":1,"message":{"type":"ready","payload":{"path":"/index.htm","title":"test""#
        check(receive(2, ready + "}}") == nil)
        func target(_ seq: Int, _ query: String) -> ReaderTarget? {
            guard case let .ready(t, _) = receive(seq, ready + #","query":"# + query + "}}")?.message else { return nil }
            return t
        }
        check(target(2, "null")?.suffix == "index.htm")
        check(target(3, #""""#)?.suffix == "index.htm?")
        check(target(4, #""a=%23%2f+""#)?.suffix == "index.htm?a=%23%2f+")
        check(target(4, "null") == nil && target(2, "null") == nil)
        let loading = #""kind":"state","doc":1,"phase":"loading","load":"#
        check(receive(5, loading + "3") == nil)
        check(receive(5, loading + "2") != nil && wire.load == 2)
        check(target(6, "null") == nil)
        check(receive(6, #""kind":"state","doc":1,"phase":"shown","load":1"#) == nil)
        check(wire.command("confirm", [:])?.contains(#""load":2"#) == true)
        check(wire.command("load", [:]) != nil && wire.doc == 2 && wire.load == 1)
        check(receive(6, loading + "2") == nil)
        check(receive(6, #""kind":"state","doc":2,"phase":"loading""#) != nil)
        check(receive(9_007_199_254_740_992, #""kind":"state","doc":2,"phase":"failed""#) == nil)
        check(wire.command("other", [:]) == nil)
        check(wire.command("theme", ["css": String(repeating: "x", count: 1 << 20)]) == nil)
        let theme = #""message":{"type":"themeApplied","payload":{"requestId":4}}"#
        let reveal = #""message":{"type":"revealResult","payload":{"requestId":5,"found":true,"resolvedBy":"fragment"}}"#
        let old = #""kind":"content","doc":2,"load":1,"#
        check(wire.current(doc: 2, load: 1))
        wire.beginReload()
        check(!wire.current(doc: 2, load: 1))
        check(receive(7, #""kind":"state","doc":2,"phase":"shown","load":1"#) == nil)
        check(receive(7, old + theme) == nil)
        check(receive(8, old + reveal) == nil)
        check(receive(9, #""kind":"state","doc":2,"phase":"loading","load":2"#) != nil)
        check(wire.current(doc: 2, load: 2) && !wire.current(doc: 2, load: 1))
        check(receive(10, old + reveal) == nil)
        check(receive(11, #""kind":"content","doc":2,"load":2,"# + theme) != nil)
        wire.beginReload()
        check(wire.command("load", [:]) != nil)
        check(!wire.current(doc: 2, load: 2) && wire.current(doc: 3, load: 1))
        check(receive(12, #""kind":"content","doc":3,"load":1,"# + reveal) != nil)
        print("WireTests: \(count) passed")
    }
}
