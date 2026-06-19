=========================
Handling XML in Bookweald
=========================

.. index:: bookweald, XML, quick-xml, libxml, XSD, FB2

Implementation details of XML processing in the Rust version of Bookweald.

Book Metadata Parsing
---------------------

When processing an FB2 file, only the metadata contained inside the ``<description>`` element is extracted.  
Because this element appears at the very beginning of the document, there is no need to parse the entire book.

**Implementation:**

* **Crate**: `quick-xml` (streaming, event-driven parser)
* Parsing stops as soon as the closing ``</description>`` tag is encountered.
* Full path-stack tracking is used to reliably match nested elements (e.g. ``description/title-info/book-title``, ``description/title-info/author/...``).
* Encoding detection and handling for legacy Russian encodings (CP1251, KOI8-R, etc.) is performed via the XML declaration.

This approach provides excellent performance and very low memory usage even on large collections.

FB2 Format Validation
----------------------

FB2 files are validated against the official **FictionBook 2.0 / 2.1** XML Schema.

**Implementation:**

* **Crate**: `libxml` (safe Rust bindings to `libxml2`)
* Full XSD validation using the real `libxml2` engine — currently the most reliable solution for the FictionBook schema.
* Supports explicit `--xsd` flag as well as automatic schema selection via namespace mapping defined in `config.json`.

.. note::

   The pure-Rust crate ``fastxml`` was evaluated but produced many false-positive errors with the official FictionBook schema.  
   Therefore **libxml** (via the ``libxml`` crate) was chosen as the primary validation backend. It works reliably with the real FictionBook XSDs.

Usage examples
--------------

::
   # Validate with explicit schema
   bookweald validate book.fb2 --xsd schemas/FictionBook.xsd

   # Validate using config.json namespace mapping
   bookweald validate *.fb2

