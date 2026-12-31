#if canImport(COpenHealthImaging)
import COpenHealthImaging
#else
import COpenHealthCore
#endif
import Foundation

public enum ImagingError: Error { case bridge, response(String) }

/// Owns a single in-memory study catalog. See the imaging command reference.
public actor ImagingSession {
    private let handle: OpaquePointer
    public init() throws {
        guard let handle = oh_imaging_new() else { throw ImagingError.bridge }
        self.handle = handle
    }
    deinit { oh_imaging_free(handle) }

    /// Returns binary data for render, video, review, roi3d, roi_stl, hu, segment_bytes, segment_brush, segment_plane, set_segment_plane, anatomy stl, metadata_export, export_zip, export_finish, export_pixels, export_raw, export_pgm and document_pdf. Other results are UTF-8 JSON.
    public func execute(_ command: String, bytes: Data = Data()) throws -> Data {
        guard !command.utf8.contains(0) else { throw ImagingError.bridge }
        var count = 0
        var error: UnsafeMutablePointer<CChar>?
        let result = command.withCString { request in
            bytes.withUnsafeBytes { buffer in
                oh_imaging_execute(handle, request, buffer.bindMemory(to: UInt8.self).baseAddress,
                                   buffer.count, &count, &error)
            }
        }
        if let error {
            defer { oh_imaging_error_free(error) }
            throw ImagingError.response(String(cString: error))
        }
        guard let result else { throw ImagingError.bridge }
        defer { oh_buffer_free(result, count) }
        return Data(bytes: result, count: count)
    }
}

extension ImagingSession {
    /// Replace this series' source-grid mask. Each byte is either zero or one, X fastest.
    public func setSegmentation(_ mask: Data, series: Int) throws {
        _ = try execute(#"{"op":"segment","series":\#(series)}"#, bytes: mask)
    }

    /// Return the whole mask or an inclusive range of source slices, without resampling.
    public func segmentation(series: Int, slices: ClosedRange<Int>? = nil) throws -> Data {
        if let range = slices {
            return try execute(#"{"op":"segment_bytes","series":\#(series),"start":\#(range.lowerBound),"end":\#(range.upperBound)}"#)
        }
        return try execute(#"{"op":"segment_bytes","series":\#(series)}"#)
    }

    public enum SlicePlane: String, Sendable { case axial, coronal, sagittal }

    /// Display order, one byte per pixel. An absent mask reads as zeros.
    public func segmentationPlane(series: Int, plane: SlicePlane, index: Int) throws -> Data {
        try execute(#"{"op":"segment_plane","series":\#(series),"plane":"\#(plane.rawValue)","index":\#(index)}"#)
    }

    /// Replace one plane and return its previous bytes for undo.
    @discardableResult
    public func replaceSegmentationPlane(_ pixels: Data, series: Int, plane: SlicePlane, index: Int) throws -> Data {
        try execute(#"{"op":"set_segment_plane","series":\#(series),"plane":"\#(plane.rawValue)","index":\#(index)}"#, bytes: pixels)
    }

    /// Paint a physical sphere or pass its previous bytes to undo the same stroke.
    public func brushSegmentation(series: Int, voxel: [Int], radiusMM: Double,
                                  erase: Bool = false, restore: Data = Data()) throws -> Data {
        guard voxel.count == 3, radiusMM.isFinite else { throw ImagingError.response("geometry") }
        let command = #"{"op":"segment_brush","series":\#(series),"voxel":\#(voxel),"radius_mm":\#(radiusMM),"erase":\#(erase)}"#
        return try execute(command, bytes: restore)
    }

    public func clearSegmentation(series: Int) throws {
        _ = try execute(#"{"op":"clear_segment","series":\#(series)}"#)
    }
}

extension ImagingSession {
    /// Preserve original DICOM bytes including patient information. Accepts archives and individual objects.
    public func exportDICOMArchive(_ inputs: [Data]) throws -> Data {
        _ = try execute(#"{"op":"export_begin"}"#)
        do {
            for input in inputs {
                _ = try execute(#"{"op":"export_add"}"#, bytes: input)
            }
            return try execute(#"{"op":"export_finish"}"#)
        } catch {
            _ = try? execute(#"{"op":"export_cancel"}"#)
            throw error
        }
    }

    /// Extract an opaque PDF attachment without opening it.
    public func embeddedPDF(_ input: Data) throws -> Data {
        try execute(#"{"op":"document_pdf"}"#, bytes: input)
    }
}

extension ImagingSession {
    /// Native axial dimensions, top row first. RGB8 for color, Float32 little-endian for scalar values.
    public func rawSlice(series: Int, index: Int) throws -> Data {
        try execute(#"{"op":"export_raw","series":\#(series),"index":\#(index)}"#)
    }
}
