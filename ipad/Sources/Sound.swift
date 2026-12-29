import AVFoundation
import os

/// What waits to be heard. As in the viewer for computers, one packet is kept back for
/// those that come late, and sound fades instead of breaking off.
final class Playout {
    static let packet = 960 // 20 ms at 48 kHz
    private static let fade = 96 // 2 ms
    private static let longest = 10 * packet
    private static let memory = 200 * packet // 4 s
    private static let room = 1 << 15

    private var lock = os_unfair_lock()
    private let left = UnsafeMutablePointer<Float>.allocate(capacity: room)
    private let right = UnsafeMutablePointer<Float>.allocate(capacity: room)
    private var first = 0
    private var gain = fade
    // The least that waited here since the last look, and how long ago that was.
    private var lowest = Int.max
    private var played = 0
    private(set) var waiting = 0
    private(set) var starved = 0

    deinit {
        left.deallocate()
        right.deallocate()
    }

    private func at(_ i: Int) -> Int { (first + i) & (Self.room - 1) }

    func push(_ l: UnsafePointer<Float>, _ r: UnsafePointer<Float>, _ count: Int) {
        os_unfair_lock_lock(&lock)
        defer { os_unfair_lock_unlock(&lock) }
        guard count > 0, waiting + count + Self.packet <= Self.room else { return }
        let starting = waiting == 0
        if starting {
            for i in 0..<Self.packet { (left[at(i)], right[at(i)]) = (0, 0) }
            waiting = Self.packet
            gain = Self.fade
        }
        for i in 0..<count {
            let part = starting && i < Self.fade ? Float(i) / Float(Self.fade) : 1
            (left[at(waiting + i)], right[at(waiting + i)]) = (l[i] * part, r[i] * part)
        }
        waiting += count
        // Much of it at once is old by now, so go on with the newest. A little stays until
        // nothing has needed it for a while.
        var skip = 0
        if waiting > Self.longest {
            skip = waiting - 2 * Self.packet
        } else if played >= Self.memory {
            if lowest > 2 * Self.packet, lowest != .max { skip = lowest - Self.packet }
            (lowest, played) = (.max, 0)
        }
        guard skip > 0 else { return }
        for i in 0..<Self.fade {
            let mix = Float(i) / Float(Self.fade), old = at(i), new = at(skip + i)
            left[new] = left[old] + mix * (left[new] - left[old])
            right[new] = right[old] + mix * (right[new] - right[old])
        }
        first = at(skip)
        waiting -= skip
    }

    /// On the thread of the device, which can't wait. What is missing stays silent.
    func pull(_ l: UnsafeMutablePointer<Float>, _ r: UnsafeMutablePointer<Float>, _ count: Int) {
        os_unfair_lock_lock(&lock)
        defer { os_unfair_lock_unlock(&lock) }
        let there = min(count, waiting)
        for i in 0..<there {
            let place = at(0)
            first = at(1)
            waiting -= 1
            gain = min(gain + 1, Self.fade, waiting)
            let part = Float(gain) / Float(Self.fade)
            (l[i], r[i]) = (left[place] * part, right[place] * part)
        }
        for i in there..<count { (l[i], r[i]) = (0, 0) }
        if there > 0 { starved += count - there }
        lowest = min(lowest, waiting)
        played += count
    }

    func clear() {
        os_unfair_lock_lock(&lock)
        waiting = 0
        os_unfair_lock_unlock(&lock)
    }
}

/// Plays the sound of one stream: Opus in stereo.
final class Sound {
    private let playout = Playout()
    private let engine = AVAudioEngine()
    private let pcm = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2)!
    private let opus: AVAudioFormat
    private let decoder: AVAudioConverter?
    private var ready = false
    private var retry = DispatchTime.now()
    #if DEBUG
    private var heard = (packets: 0, loudest: Float(0))
    #endif

    init() {
        var format = AudioStreamBasicDescription(
            mSampleRate: 48000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
            mFramesPerPacket: UInt32(Playout.packet), mBytesPerFrame: 0, mChannelsPerFrame: 2, mBitsPerChannel: 0, mReserved: 0)
        opus = AVAudioFormat(streamDescription: &format)!
        decoder = AVAudioConverter(from: opus, to: pcm)
    }

    /// Begins with the first sound, so silent streams leave the sound of other apps alone.
    private func start() -> Bool {
        if engine.isRunning { return true }
        // Such as during a call.
        guard DispatchTime.now() >= retry else { return false }
        retry = .now() + 1
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, options: .mixWithOthers)
            try? session.setPreferredIOBufferDuration(0.005)
            try session.setActive(true)
            if !ready {
                let source = AVAudioSourceNode(format: pcm) { [playout] _, _, count, buffers in
                    let sides = UnsafeMutableAudioBufferListPointer(buffers)
                    guard sides.count == 2, let l = sides[0].mData, let r = sides[1].mData else { return noErr }
                    playout.pull(l.assumingMemoryBound(to: Float.self), r.assumingMemoryBound(to: Float.self), Int(count))
                    return noErr
                }
                engine.attach(source)
                engine.connect(source, to: engine.mainMixerNode, format: pcm)
                ready = true
            }
            #if DEBUG
            if ProcessInfo.processInfo.environment["OMAPORTAL_TEST"] != nil { engine.mainMixerNode.outputVolume = 0 }
            #endif
            playout.clear()
            try engine.start()
            return true
        } catch {
            NSLog("No sound: %@", error.localizedDescription)
            return false
        }
    }

    /// On the thread of the stream.
    func play(_ packet: Data) {
        guard let decoder, !packet.isEmpty, start(),
              let samples = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(2 * Playout.packet)) else { return }
        let input = AVAudioCompressedBuffer(format: opus, packetCapacity: 1, maximumPacketSize: packet.count)
        packet.copyBytes(to: input.data.assumingMemoryBound(to: UInt8.self), count: packet.count)
        input.byteLength = UInt32(packet.count)
        input.packetCount = 1
        input.packetDescriptions?.pointee = AudioStreamPacketDescription(
            mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(packet.count))
        var given = false
        var problem: NSError?
        decoder.convert(to: samples, error: &problem) { _, status in
            status.pointee = given ? .noDataNow : .haveData
            defer { given = true }
            return given ? nil : input
        }
        guard problem == nil, let sides = samples.floatChannelData else { return }
        let count = Int(samples.frameLength)
        playout.push(sides[0], sides[1], count)
        #if DEBUG
        if ProcessInfo.processInfo.environment["OMAPORTAL_TEST"] != nil {
            heard.packets += 1
            for i in 0..<count { heard.loudest = max(heard.loudest, abs(sides[0][i])) }
            if heard.packets % 50 == 0 {
                NSLog("Sound: %d packets, %d frames in the last, loudest %.3f, waiting %d, starved %d", heard.packets, count, heard.loudest, playout.waiting, playout.starved)
            }
        }
        #endif
    }

    func end() {
        engine.stop()
        playout.clear()
    }
}
