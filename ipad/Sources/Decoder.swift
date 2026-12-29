import CoreMedia
import VideoToolbox

/// Turns compressed pictures into ones to show, with the iPad's own chip.
final class Decoder {
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?

    func learn(_ data: Data) {
        guard let codec = data.first else { return }
        var sets: [[UInt8]] = []
        var rest = data.dropFirst()
        while rest.count > 4 {
            let length = rest.prefix(4).reduce(0) { $0 << 8 | Int($1) }
            rest = rest.dropFirst(4)
            sets.append([UInt8](rest.prefix(length)))
            rest = rest.dropFirst(length)
        }
        let pointers = sets.map { set in
            let copy = UnsafeMutablePointer<UInt8>.allocate(capacity: set.count)
            copy.initialize(from: set, count: set.count)
            return UnsafePointer(copy)
        }
        defer { pointers.forEach { $0.deallocate() } }
        var new: CMVideoFormatDescription?
        let status = codec == 1
            ? CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                allocator: nil, parameterSetCount: sets.count, parameterSetPointers: pointers,
                parameterSetSizes: sets.map(\.count), nalUnitHeaderLength: 4, extensions: nil, formatDescriptionOut: &new)
            : CMVideoFormatDescriptionCreateFromH264ParameterSets(
                allocator: nil, parameterSetCount: sets.count, parameterSetPointers: pointers,
                parameterSetSizes: sets.map(\.count), nalUnitHeaderLength: 4, formatDescriptionOut: &new)
        guard status == noErr, let new else { return NSLog("Unknown video format: %d", status) }
        format = new
        if let session, VTDecompressionSessionCanAcceptFormatDescription(session, formatDescription: new) { return }
        end()
        let pixels = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ] as CFDictionary
        VTDecompressionSessionCreate(
            allocator: nil, formatDescription: new, decoderSpecification: nil,
            imageBufferAttributes: pixels, outputCallback: nil, decompressionSessionOut: &session)
        if let session { VTSessionSetProperty(session, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue) }
    }

    /// Returns when the picture is there.
    func decode(_ data: Data) -> CVPixelBuffer? {
        guard let session, let format else { return nil }
        var block: CMBlockBuffer?
        var sample: CMSampleBuffer?
        var size = data.count
        guard CMBlockBufferCreateWithMemoryBlock(
            allocator: nil, memoryBlock: nil, blockLength: size, blockAllocator: nil, customBlockSource: nil,
            offsetToData: 0, dataLength: size, flags: 0, blockBufferOut: &block) == noErr, let block,
            data.withUnsafeBytes({ CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: size) }) == noErr,
            CMSampleBufferCreateReady(
                allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1,
                sampleTimingEntryCount: 0, sampleTimingArray: nil, sampleSizeEntryCount: 1,
                sampleSizeArray: &size, sampleBufferOut: &sample) == noErr, let sample
        else { return nil }
        var picture: CVPixelBuffer?
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) { status, _, image, _, _ in
            if status == noErr { picture = image }
        }
        if status != noErr { NSLog("Could not decode: %d", status) }
        return picture
    }

    func end() {
        if let session { VTDecompressionSessionInvalidate(session) }
        session = nil
    }
    deinit { end() }
}
