//! The ONNX Runtime backend: vision encoder-decoder models (TexTeller).
//!
//! `ort` is still a release candidate, so it stays inside this module: the
//! rest of the recognizer sees only [`Backend`].

use std::time::Instant;

use inktex_core::render::GrayImage;
use ndarray::{Array, Array2, ArrayD, Axis, IxDyn};
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::{DynValue, Tensor};

use crate::backend::{Backend, Candidate, Timings};
use crate::detok::Detokenizer;
use crate::manifest::{Architecture, Decoder, Input, Model};
use crate::{Error, preprocess};

impl From<ort::Error> for Error {
    fn from(e: ort::Error) -> Error {
        Error::new(format!("onnxruntime: {e}"))
    }
}

pub struct OnnxBackend {
    encoder: Session,
    decoder: Session,
    input: Input,
    decoding: Decoder,
    detok: Detokenizer,
    /// The decoder's `past_key_values.*` inputs, in declaration order.
    past_names: Vec<String>,
    last: Timings,
}

impl OnnxBackend {
    pub fn load(model: &Model, threads: usize) -> Result<OnnxBackend, Error> {
        let m = &model.manifest;
        if m.architecture != Architecture::VisionEncoderDecoder {
            return Err(Error::new(format!("{:?} is not supported", m.architecture)));
        }
        let env = ort::init().with_name("inktex").build()?;
        let session = |file: &str| -> Result<Session, Error> {
            let path = model.file(file);
            let builder_err = |e: ort::Error<_>| Error::new(format!("onnxruntime: {e}"));
            Session::builder(&env)?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(builder_err)?
                .with_intra_threads(threads)
                .map_err(builder_err)?
                .commit_from_file(&path)
                .map_err(|e| Error::new(format!("{}: {e}", path.display())))
        };
        let encoder = session(&m.files.encoder)?;
        let decoder = session(&m.files.decoder)?;
        let tokenizer = model.file(&m.files.tokenizer);
        let detok = Detokenizer::from_json(
            &std::fs::read_to_string(&tokenizer)
                .map_err(|e| Error::new(format!("{}: {e}", tokenizer.display())))?,
        )?;
        let past_names = decoder
            .inputs()
            .iter()
            .map(|i| i.name().to_string())
            .filter(|n| n.starts_with("past_key_values."))
            .collect();
        Ok(OnnxBackend {
            encoder,
            decoder,
            input: m.input.clone(),
            decoding: m.decoder.clone(),
            detok,
            past_names,
            last: Timings::default(),
        })
    }

    /// Greedy decoding with the KV cache. Returns token ids (without the
    /// start token) and the mean log-probability of the chosen tokens.
    fn decode(&mut self, hidden: &ArrayD<f32>) -> Result<(Vec<i64>, f64), Error> {
        let heads_shape = |name: &str| -> Result<Vec<usize>, Error> {
            // [batch, heads, 0, head_dim] for the empty first-step cache.
            let input = self
                .decoder
                .inputs()
                .iter()
                .find(|i| i.name() == name)
                .ok_or_else(|| Error::new(format!("decoder has no input {name}")))?;
            let dims = input
                .dtype()
                .tensor_shape()
                .ok_or_else(|| Error::new(format!("{name} is not a tensor")))?;
            Ok(dims
                .iter()
                .enumerate()
                .map(|(i, &d)| match i {
                    0 => 1,
                    2 => 0,
                    _ => d.max(1) as usize,
                })
                .collect())
        };
        let mut past: Vec<ArrayD<f32>> = self
            .past_names
            .clone()
            .iter()
            .map(|n| Ok(Array::zeros(IxDyn(&heads_shape(n)?))))
            .collect::<Result<_, Error>>()?;
        let present_names: Vec<String> = self
            .past_names
            .iter()
            .map(|n| n.replacen("past_key_values", "present", 1))
            .collect();

        let mut ids = Vec::new();
        let mut token = self.decoding.start_token;
        let mut logprob = 0.0f64;
        for step in 0..self.decoding.max_tokens {
            let mut inputs: Vec<(String, DynValue)> = vec![
                (
                    "input_ids".into(),
                    Tensor::from_array(Array2::from_shape_vec((1, 1), vec![token]).expect("1x1"))?
                        .into_dyn(),
                ),
                (
                    "encoder_hidden_states".into(),
                    Tensor::from_array(hidden.clone())?.into_dyn(),
                ),
                (
                    "use_cache_branch".into(),
                    Tensor::from_array(
                        Array::from_shape_vec(IxDyn(&[1]), vec![step > 0]).expect("1"),
                    )?
                    .into_dyn(),
                ),
            ];
            for (name, value) in self.past_names.iter().zip(&past) {
                inputs.push((name.clone(), Tensor::from_array(value.clone())?.into_dyn()));
            }
            let out = self.decoder.run(inputs)?;
            let logits = out["logits"].try_extract_array::<f32>()?;
            let last = logits.index_axis(Axis(1), logits.shape()[1] - 1);
            let row: Vec<f32> = last.iter().copied().collect();
            let (best, best_logit) = row
                .iter()
                .copied()
                .enumerate()
                .fold((0, f32::MIN), |b, (i, v)| if v > b.1 { (i, v) } else { b });
            let log_sum_exp = row
                .iter()
                .map(|&v| ((v - best_logit) as f64).exp())
                .sum::<f64>()
                .ln();
            logprob -= log_sum_exp; // log p(best) = best - (best + lse)
            for (i, name) in present_names.iter().enumerate() {
                // The encoder (cross-attention) cache is computed once, at
                // step 0; later steps return placeholders for it.
                if step == 0 || name.contains(".decoder.") {
                    past[i] = out[name.as_str()].try_extract_array::<f32>()?.to_owned();
                }
            }
            token = best as i64;
            if token == self.decoding.end_token {
                break;
            }
            ids.push(token);
        }
        let n = (ids.len() + 1) as f64;
        Ok((ids, logprob / n))
    }
}

impl Backend for OnnxBackend {
    fn id(&self) -> &'static str {
        "onnxruntime"
    }

    fn last_timings(&self) -> Option<Timings> {
        Some(self.last)
    }

    fn recognize(&mut self, image: &GrayImage, _max: usize) -> Result<Vec<Candidate>, Error> {
        let t = Instant::now();
        let pixels = preprocess::to_tensor(image, &self.input);
        let preprocess = t.elapsed();

        let t = Instant::now();
        let out = self
            .encoder
            .run(ort::inputs!["pixel_values" => Tensor::from_array(pixels)?])?;
        let hidden = out["last_hidden_state"]
            .try_extract_array::<f32>()?
            .to_owned();
        drop(out);
        let encode = t.elapsed();

        let t = Instant::now();
        let (ids, score) = self.decode(&hidden)?;
        let decode = t.elapsed();
        self.last = Timings {
            preprocess,
            encode,
            decode,
            tokens: ids.len(),
        };
        let latex = crate::postprocess(&self.detok.decode(&ids));
        Ok(if latex.is_empty() {
            Vec::new()
        } else {
            vec![Candidate { latex, score }]
        })
    }
}
