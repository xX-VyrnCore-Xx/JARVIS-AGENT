import Darwin
import Foundation
import IOKit

/// Real host measurements. Every value is `nil` when the OS cannot provide it: absent is never zero.
struct HostSample: Sendable, Equatable {
    var cpu: Double?        // 0...1
    var ram: Double?        // 0...1 (active + wired + compressed over physical)
    var ramUsedBytes: UInt64?
    var ramTotalBytes: UInt64
    var gpu: Double?        // 0...1, when the GPU driver reports utilisation
    var disk: Double?       // 0...1 used share of the system volume
    var uptime: TimeInterval
}

final class HostSampler: @unchecked Sendable {
    private var previous: host_cpu_load_info?
    private let lock = NSLock()

    func sample() -> HostSample {
        lock.lock(); defer { lock.unlock() }
        let total = ProcessInfo.processInfo.physicalMemory
        let (ram, used) = Self.memory(total: total)
        return HostSample(
            cpu: cpuLoad(), ram: ram, ramUsedBytes: used, ramTotalBytes: total,
            gpu: Self.gpuUtilisation(), disk: Self.diskUsed(), uptime: ProcessInfo.processInfo.systemUptime
        )
    }

    private func cpuLoad() -> Double? {
        var size = mach_msg_type_number_t(MemoryLayout<host_cpu_load_info_data_t>.stride / MemoryLayout<integer_t>.stride)
        var info = host_cpu_load_info()
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(size)) {
                host_statistics(mach_host_self(), HOST_CPU_LOAD_INFO, $0, &size)
            }
        }
        guard kr == KERN_SUCCESS else { return nil }
        defer { previous = info }
        guard let p = previous else { return nil }
        let now = ticks(info), before = ticks(p)
        func d(_ i: Int32) -> UInt64 {
            let idx = Int(i)
            return UInt64(now[idx]) &- UInt64(before[idx])
        }
        let user = d(CPU_STATE_USER), sys = d(CPU_STATE_SYSTEM), idle = d(CPU_STATE_IDLE), nice = d(CPU_STATE_NICE)
        let busy = user + sys + nice
        let all = busy + idle
        return all == 0 ? nil : Double(busy) / Double(all)
    }

    private static func memory(total: UInt64) -> (Double?, UInt64?) {
        var size = mach_msg_type_number_t(MemoryLayout<vm_statistics64_data_t>.stride / MemoryLayout<integer_t>.stride)
        var s = vm_statistics64()
        let kr = withUnsafeMutablePointer(to: &s) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(size)) {
                host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &size)
            }
        }
        guard kr == KERN_SUCCESS, total > 0 else { return (nil, nil) }
        let page = UInt64(getpagesize())
        let used = (UInt64(s.active_count) + UInt64(s.wire_count) + UInt64(s.compressor_page_count)) * page
        return (min(1, Double(used) / Double(total)), used)
    }

    private static func diskUsed() -> Double? {
        let url = URL(fileURLWithPath: "/")
        guard let v = try? url.resourceValues(forKeys: [.volumeTotalCapacityKey, .volumeAvailableCapacityForImportantUsageKey]),
              let total = v.volumeTotalCapacity, total > 0,
              let free = v.volumeAvailableCapacityForImportantUsage
        else { return nil }
        return min(1, max(0, 1 - Double(free) / Double(total)))
    }

    /// GPU "Device Utilization %" from the accelerator driver (Apple Silicon and AMD/Intel expose it).
    private static func gpuUtilisation() -> Double? {
        var it: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOAccelerator"), &it) == KERN_SUCCESS else { return nil }
        defer { IOObjectRelease(it) }
        var best: Double?
        while case let svc = IOIteratorNext(it), svc != 0 {
            defer { IOObjectRelease(svc) }
            guard let raw = IORegistryEntryCreateCFProperty(svc, "PerformanceStatistics" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue(),
                  let dict = raw as? [String: Any]
            else { continue }
            if let n = dict["Device Utilization %"] as? NSNumber {
                best = max(best ?? 0, n.doubleValue / 100)
            }
        }
        return best.map { min(1, max(0, $0)) }
    }
}

private func ticks(_ c: host_cpu_load_info) -> [UInt32] {
    [c.cpu_ticks.0, c.cpu_ticks.1, c.cpu_ticks.2, c.cpu_ticks.3]
}
