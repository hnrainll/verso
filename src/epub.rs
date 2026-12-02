use anyhow::{Context, Result, bail};
use percent_encoding::percent_decode_str;
use roxmltree::Document;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek},
    path::Path,
};
use zip::ZipArchive;

const MAX_CONTAINER_BYTES: usize = 256 * 1024;
const MAX_OPF_BYTES: usize = 4 * 1024 * 1024;
const MAX_COVER_BYTES: usize = 20 * 1024 * 1024;

pub struct Epub {
    pub title: String,
    pub author: String,
    pub cover: Option<Vec<u8>>,
}

fn read_entry_limited<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let entry = zip.by_name(path)?;
    if entry.size() > max_bytes as u64 {
        bail!("EPUB 内条目 {path} 超出大小限制");
    }
    let mut bytes = Vec::with_capacity((entry.size() as usize).min(max_bytes));
    entry.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        bail!("EPUB 内条目 {path} 超出大小限制");
    }
    Ok(bytes)
}

fn join_zip(base: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    let decoded =
        percent_decode_str(relative.split('#').next().unwrap_or(relative)).decode_utf8_lossy();
    for part in decoded.split('/') {
        match part {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

pub fn parse(path: &Path) -> Result<Epub> {
    parse_reader(File::open(path)?)
}

pub fn parse_reader<R: Read + Seek>(reader: R) -> Result<Epub> {
    let mut zip = ZipArchive::new(reader)?;
    crate::book::validate_zip_archive(&zip)?;
    let container = String::from_utf8(read_entry_limited(
        &mut zip,
        "META-INF/container.xml",
        MAX_CONTAINER_BYTES,
    )?)?;
    let container_doc = Document::parse(&container)?;
    let opf_path = container_doc
        .descendants()
        .find(|node| node.tag_name().name() == "rootfile")
        .and_then(|node| node.attribute("full-path"))
        .context("EPUB 中缺少 OPF 文件")?
        .to_owned();
    let opf = String::from_utf8(read_entry_limited(&mut zip, &opf_path, MAX_OPF_BYTES)?)?;
    let doc = Document::parse(&opf)?;
    let title = doc
        .descendants()
        .find(|node| node.tag_name().name() == "title")
        .and_then(|node| node.text())
        .unwrap_or("Untitled")
        .trim()
        .to_owned();
    let author = doc
        .descendants()
        .find(|node| node.tag_name().name() == "creator")
        .and_then(|node| node.text())
        .unwrap_or("")
        .trim()
        .to_owned();
    let base = opf_path
        .rsplit_once('/')
        .map(|(base, _)| base)
        .unwrap_or("");
    let manifest: HashMap<String, (String, String)> = doc
        .descendants()
        .filter(|node| node.tag_name().name() == "item")
        .filter_map(|node| {
            Some((
                node.attribute("id")?.to_owned(),
                (
                    node.attribute("href")?.to_owned(),
                    node.attribute("properties").unwrap_or("").to_owned(),
                ),
            ))
        })
        .collect();
    let cover_id = doc
        .descendants()
        .find(|node| node.tag_name().name() == "meta" && node.attribute("name") == Some("cover"))
        .and_then(|node| node.attribute("content"));
    let cover_href = cover_id.and_then(|id| manifest.get(id)).or_else(|| {
        manifest
            .values()
            .find(|(_, props)| props.split_whitespace().any(|prop| prop == "cover-image"))
    });
    let cover = cover_href.and_then(|(href, _)| {
        read_entry_limited(&mut zip, &join_zip(base, href), MAX_COVER_BYTES).ok()
    });
    Ok(Epub {
        title,
        author,
        cover,
    })
}

#[cfg(test)]
mod tests {
    use super::{MAX_CONTAINER_BYTES, join_zip, parse, parse_reader};
    use std::{
        fs::File,
        io::{Cursor, Write},
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn resolves_package_relative_cover() {
        assert_eq!(
            join_zip("OPS/content", "../images/cover.png#front"),
            "OPS/images/cover.png"
        );
    }

    #[test]
    fn imports_image_only_book() {
        let path =
            std::env::temp_dir().join(format!("verso-{}.epub", uuid::Uuid::new_v4()));
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        let options = SimpleFileOptions::default();
        for (name, body) in [
            (
                "META-INF/container.xml",
                "<container><rootfiles><rootfile full-path='OPS/book.opf'/></rootfiles></container>",
            ),
            (
                "OPS/book.opf",
                "<package><metadata><title>Picture Book</title><creator>Artist</creator></metadata><manifest><item id='page' href='page.xhtml'/><item id='cover' href='../images/cover.png' properties='cover-image'/></manifest><spine><itemref idref='page'/></spine></package>",
            ),
            (
                "OPS/page.xhtml",
                "<html><body><img src='page.png' /></body></html>",
            ),
            ("images/cover.png", "cover-image-bytes"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let epub = parse(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(epub.title, "Picture Book");
        assert_eq!(epub.author, "Artist");
        assert_eq!(epub.cover.as_deref(), Some(b"cover-image-bytes".as_slice()));
    }

    #[test]
    fn rejects_oversized_container_xml() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            zip.start_file("META-INF/container.xml", SimpleFileOptions::default())
                .unwrap();
            let oversized = vec![b'A'; MAX_CONTAINER_BYTES + 16];
            zip.write_all(&oversized).unwrap();
            zip.finish().unwrap();
        }
        buf.set_position(0);
        assert!(parse_reader(buf).is_err());
    }
}
