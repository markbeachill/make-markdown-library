//! Picture descriptions from an AI model running on this PC.
//!
//! Only addresses on this PC are accepted, so pictures never leave it.

use crate::config::Describe;
use anyhow::{Context, Result, bail};
use base64::Engine;
use std::path::Path;
use std::time::Duration;

pub fn check_address(address: &str) -> Result<()> {
    let rest = address.trim().strip_prefix("http://").context("The AI address must start with http:// and be on this PC.")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains('@') {
        bail!("The AI address is not valid.");
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    if !matches!(name.to_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1") {
        bail!("Pictures are only described by a model on this PC. Use an address such as http://localhost:1234/v1.");
    }
    Ok(())
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        // A redirect or proxy could lead off this PC.
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}

/// The models the local AI program offers.
pub fn models(address: &str) -> Result<Vec<String>> {
    check_address(address)?;
    let url = format!("{}/models", address.trim_end_matches('/'));
    let v: serde_json::Value = agent(5)
        .get(&url)
        .call()
        .context("No AI program answered at that address. Start LM Studio or Ollama first.")?
        .body_mut()
        .read_json()?;
    Ok(v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from)).collect())
}

pub fn describe(c: &Describe, picture: &Path) -> Result<String> {
    check_address(&c.address)?;
    let img = image::ImageReader::open(picture)?.with_guessed_format()?.decode()?;
    let img = if img.width().max(img.height()) > 1600 { img.thumbnail(1600, 1600) } else { img };
    let mut jpg = std::io::Cursor::new(vec![]);
    image::DynamicImage::ImageRgb8(img.to_rgb8()).write_to(&mut jpg, image::ImageFormat::Jpeg)?;
    let data = base64::engine::general_purpose::STANDARD.encode(jpg.into_inner());
    let body = serde_json::json!({
        "model": c.model, "temperature": 0.1, "max_tokens": 900,
        "messages": [{ "role": "user", "content": [
            { "type": "text", "text": c.prompt },
            { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{data}") } }
        ]}]
    });
    let url = format!("{}/chat/completions", c.address.trim_end_matches('/'));
    let v: serde_json::Value = agent(300).post(&url).send_json(body)?.body_mut().read_json()?;
    let text = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
    // Reasoning models may include their thinking.
    let text = text.rsplit("</think>").next().unwrap_or("").trim().to_string();
    if text.is_empty() {
        bail!("the AI model gave no description");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::check_address;

    #[test]
    fn only_this_pc_is_allowed() {
        for ok in ["http://localhost:1234/v1", "http://127.0.0.1:11434/v1", "http://[::1]:80/v1"] {
            assert!(check_address(ok).is_ok(), "{ok}");
        }
        for bad in ["https://api.openai.com/v1", "http://localhost.example.com/", "http://localhost@example.com/", "http://192.168.1.4:1234/v1", "localhost:1234"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }
}
